//! Real mouse and keyboard input, sent only while the right window is in front.

use crate::{watch, win};
use deepdive_types::{Click, ScreenError, System};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::*,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

/// Marks input that DeepDive sent.
use deepdive_types::OWN_INPUT as MARK;

/// One stretch of real input. It ends the moment the person steps in or another window comes to the front,
/// and whatever is still held down is let go when it is dropped.
pub struct Hands {
    window: HWND,
    takeovers: u32,
    held: Vec<INPUT>,
    pub sent: bool,
}

impl Hands {
    /// Brings `window` to the front and waits for the person to let go of Ctrl, Alt, Shift and Windows,
    /// which would turn typed letters into commands.
    pub fn on(window: HWND) -> Result<Self, ScreenError> {
        let takeovers = watch::takeovers();
        bring_front(window)?;
        let until = Instant::now() + Duration::from_millis(600);
        while [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN, VK_LBUTTON, VK_RBUTTON].iter().any(|k| down(*k)) {
            if Instant::now() > until {
                return Err(ScreenError::Failed("a key or mouse button is being held down".into()));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(Self { window, takeovers, held: Vec::new(), sent: false })
    }

    /// The person has not stepped in since the start, as far as anyone is watching.
    pub fn alone(&self) -> bool {
        watch::takeovers() == self.takeovers
    }

    fn may_go_on(&self) -> Result<(), ScreenError> {
        let why = if !self.alone() {
            "you took over"
        } else if !in_front(self.window) {
            "another window came to the front"
        } else {
            return Ok(());
        };
        Err(self.ended(why))
    }

    fn ended(&self, why: &str) -> ScreenError {
        if self.sent { ScreenError::Unknown(why.into()) } else { ScreenError::Failed(why.into()) }
    }

    fn send(&mut self, inputs: &[INPUT]) -> Result<(), ScreenError> {
        self.may_go_on()?;
        let n = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) } as usize;
        self.sent |= n > 0;
        if n < inputs.len() {
            // Whatever went down in the part that was sent must come up again.
            let ups: Vec<INPUT> = inputs[..n].iter().filter_map(release).collect();
            unsafe { SendInput(&ups, size_of::<INPUT>() as i32) };
            return Err(self.ended("Windows did not accept the input; the app may be running as administrator"));
        }
        Ok(())
    }

    /// Lets the app work through what was sent, so the next part does not run ahead of it.
    fn settle(&self) {
        win::answers(self.window, 500);
    }

    pub fn chord(&mut self, keys: &[VIRTUAL_KEY]) -> Result<(), ScreenError> {
        let mut all: Vec<INPUT> = keys.iter().map(|k| key(*k, false)).collect();
        all.extend(keys.iter().rev().map(|k| key(*k, true)));
        self.send(&all)?;
        self.settle();
        Ok(())
    }

    /// `line` is what a new line becomes: Enter in a document, Shift+Enter where Enter might send a message.
    pub fn text(&mut self, text: &str, line: &[VIRTUAL_KEY]) -> Result<(), ScreenError> {
        let text = text.replace("\r\n", "\n");
        for (i, part) in text.split('\n').enumerate() {
            if i > 0 {
                self.chord(line)?;
            }
            let units: Vec<u16> = part.encode_utf16().collect();
            for some in units.chunks(24) {
                let keys: Vec<INPUT> = some.iter().flat_map(|u| [unicode(*u, false), unicode(*u, true)]).collect();
                self.send(&keys)?;
                self.settle();
            }
        }
        Ok(())
    }

    /// The point must show this window, not something lying over it.
    fn uncovered(&self, at: (i32, i32)) -> Result<(), ScreenError> {
        let hit = unsafe { GetAncestor(WindowFromPoint(POINT { x: at.0, y: at.1 }), GA_ROOT) };
        if win::belongs(hit, self.window) && !win::is_ours(hit) {
            Ok(())
        } else {
            Err(self.ended("something is covering this control"))
        }
    }

    pub fn click(&mut self, at: (i32, i32), click: Click) -> Result<(), ScreenError> {
        self.uncovered(at)?;
        let was = pointer();
        let (d, u) = if click == Click::Right { (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP) } else { (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) };
        // One batch, so the person's own movement cannot land between moving and pressing.
        let mut all = vec![to(at), mouse(d, 0), mouse(u, 0)];
        if click == Click::Double {
            all.extend([mouse(d, 0), mouse(u, 0)]);
        }
        self.send(&all)?;
        self.settle();
        self.put_back(was);
        Ok(())
    }

    pub fn wheel(&mut self, at: (i32, i32), notches: i32) -> Result<(), ScreenError> {
        self.uncovered(at)?;
        let was = pointer();
        self.send(&[to(at)])?;
        for _ in 0..notches.unsigned_abs().min(50) {
            self.send(&[mouse(MOUSEEVENTF_WHEEL, -120 * notches.signum())])?;
        }
        self.settle();
        self.put_back(was);
        Ok(())
    }

    pub fn drag(&mut self, from: (i32, i32), dest: (i32, i32)) -> Result<(), ScreenError> {
        self.uncovered(from)?;
        self.send(&[to(from)])?;
        self.settle();
        self.held.push(mouse(MOUSEEVENTF_LEFTUP, 0));
        self.send(&[mouse(MOUSEEVENTF_LEFTDOWN, 0)])?;
        const STEPS: i32 = 14;
        for i in 1..=STEPS {
            // Apps start a drag only after they have seen several separate movements.
            std::thread::sleep(Duration::from_millis(8));
            let along = |a: i32, b: i32| a + (b - a) * i / STEPS;
            self.send(&[to((along(from.0, dest.0), along(from.1, dest.1)))])?;
            self.settle();
        }
        self.uncovered(dest)?;
        self.send(&[mouse(MOUSEEVENTF_LEFTUP, 0)])?;
        self.held.clear();
        self.settle();
        Ok(())
    }

    fn put_back(&self, was: (i32, i32)) {
        if self.alone() {
            unsafe { SendInput(&[to(was)], size_of::<INPUT>() as i32) };
        }
    }
}

impl Drop for Hands {
    fn drop(&mut self) {
        if !self.held.is_empty() {
            unsafe { SendInput(&self.held, size_of::<INPUT>() as i32) };
        }
    }
}

fn down(k: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(k.0 as i32) < 0 }
}

fn pointer() -> (i32, i32) {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

pub fn in_front(window: HWND) -> bool {
    win::belongs(unsafe { GetForegroundWindow() }, window)
}

pub fn bring_front(window: HWND) -> Result<(), ScreenError> {
    if in_front(window) {
        return Ok(());
    }
    if !win::exists(window) {
        return Err(ScreenError::Closed);
    }
    if !win::answers(window, 500) {
        return Err(ScreenError::Failed("the app is not responding".into()));
    }
    unsafe {
        if win::minimised(window) {
            let _ = ShowWindowAsync(window, SW_RESTORE);
        }
        let popup = GetLastActivePopup(window);
        let goal = if popup.is_invalid() { window } else { popup };
        let _ = SetForegroundWindow(goal);
        if !arrived(window, 60) {
            // Windows only lets the program with the latest input change the front window; an empty movement counts.
            SendInput(&[mouse(MOUSEEVENTF_MOVE, 0)], size_of::<INPUT>() as i32);
            let _ = SetForegroundWindow(goal);
        }
    }
    if arrived(window, 400) { Ok(()) } else { Err(ScreenError::Failed("Windows did not let the app come to the front".into())) }
}

/// The front window before work in the background. A program that has never been in front since it was started
/// may still bring itself forward once, for example when its button is pressed.
#[derive(Clone, Copy)]
pub struct Front {
    was: HWND,
    window: HWND,
    at: Instant,
    input: u32,
}

impl Front {
    pub fn before(window: HWND) -> Option<Self> {
        let was = unsafe { GetForegroundWindow() };
        let other = !was.is_invalid() && !win::belongs(was, window);
        other.then(|| Self { was, window, at: Instant::now(), input: last_input() })
    }

    /// Whether the app came to the front by itself. Asks Windows to bring the old window back, without sending
    /// any input for it, so Windows may refuse. Does nothing once the person may have chosen the window themselves.
    pub fn taken(&self) -> bool {
        let theirs = last_input() != self.input && self.at.elapsed() > Duration::from_millis(150);
        let taken = self.at.elapsed() < Duration::from_secs(1) && !theirs && in_front(self.window) && !down(VK_LBUTTON);
        if taken && win::exists(self.was) {
            let _ = unsafe { SetForegroundWindow(self.was) };
        }
        taken
    }
}

fn last_input() -> u32 {
    let mut l = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let _ = unsafe { GetLastInputInfo(&mut l) };
    l.dwTime
}

fn arrived(window: HWND, ms: u64) -> bool {
    let until = Instant::now() + Duration::from_millis(ms);
    while !in_front(window) {
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    win::answers(window, 500)
}

fn key(k: VIRTUAL_KEY, up: bool) -> INPUT {
    let extended = matches!(k.0, 0x21..=0x28 | 0x2c..=0x2e | 0x5b..=0x5d | 0x6f | 0x90);
    let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    let scan = unsafe { MapVirtualKeyW(k.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    board(KEYBDINPUT { wVk: k, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: MARK })
}

fn unicode(u: u16, up: bool) -> INPUT {
    let flags = if up { KEYEVENTF_UNICODE | KEYEVENTF_KEYUP } else { KEYEVENTF_UNICODE };
    board(KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: u, dwFlags: flags, time: 0, dwExtraInfo: MARK })
}

/// The keys on a keyboard that work whatever window is in front.
pub fn system(what: System, times: u32) -> Result<(), ScreenError> {
    let key = match what {
        System::VolumeUp => VK_VOLUME_UP,
        System::VolumeDown => VK_VOLUME_DOWN,
        System::Mute | System::Unmute => return super::apps::sound(None, Some(what == System::Mute)),
        System::SetVolume => return super::apps::sound(Some(times), None),
        System::PlayPause => VK_MEDIA_PLAY_PAUSE,
        System::Next => VK_MEDIA_NEXT_TRACK,
        System::Previous => VK_MEDIA_PREV_TRACK,
        System::ShowDesktop => return super::win::show_desktop(),
        System::Lock => return super::win::lock(),
    };
    let press = |up| {
        let flags = if up { KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP } else { KEYEVENTF_EXTENDEDKEY };
        board(KEYBDINPUT { wVk: key, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: MARK })
    };
    let all: Vec<INPUT> = (0..times.min(50)).flat_map(|_| [press(false), press(true)]).collect();
    match unsafe { SendInput(&all, size_of::<INPUT>() as i32) } as usize {
        n if n == all.len() => Ok(()),
        0 => Err(ScreenError::Failed("Windows did not accept the key".into())),
        _ => Err(ScreenError::Unknown("Windows accepted only some of the keys".into())),
    }
}

fn board(ki: KEYBDINPUT) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, wheel: i32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: wheel as u32, dwFlags: flags, time: 0, dwExtraInfo: MARK } } }
}

fn to(at: (i32, i32)) -> INPUT {
    let m = |i| unsafe { GetSystemMetrics(i) };
    let (dx, dy) = absolute(at, (m(SM_XVIRTUALSCREEN), m(SM_YVIRTUALSCREEN), m(SM_CXVIRTUALSCREEN), m(SM_CYVIRTUALSCREEN)));
    let mut i = mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, 0);
    i.Anonymous.mi.dx = dx;
    i.Anonymous.mi.dy = dy;
    i
}

/// Screen pixels to the 0..65535 grid that covers all monitors together, rounded so that Windows lands on the same pixel.
fn absolute(at: (i32, i32), (left, top, wide, high): (i32, i32, i32, i32)) -> (i32, i32) {
    let one = |v: i32, start: i32, size: i32| (((v - start) as i64 * 65536 + 32768) / size.max(1) as i64) as i32;
    (one(at.0, left, wide), one(at.1, top, high))
}

/// The input that lets go of what this one pressed.
fn release(i: &INPUT) -> Option<INPUT> {
    let mut r = *i;
    unsafe {
        if i.r#type == INPUT_KEYBOARD {
            if i.Anonymous.ki.dwFlags.contains(KEYEVENTF_KEYUP) {
                return None;
            }
            r.Anonymous.ki.dwFlags |= KEYEVENTF_KEYUP;
            return Some(r);
        }
        let f = i.Anonymous.mi.dwFlags;
        r.Anonymous.mi.dwFlags = if f == MOUSEEVENTF_LEFTDOWN {
            MOUSEEVENTF_LEFTUP
        } else if f == MOUSEEVENTF_RIGHTDOWN {
            MOUSEEVENTF_RIGHTUP
        } else {
            return None;
        };
    }
    Some(r)
}

/// "ctrl+shift+s" as virtual keys, modifiers first.
pub fn parse(keys: &str) -> Option<Vec<VIRTUAL_KEY>> {
    let lower = keys.trim().to_lowercase();
    // "ctrl++" means Ctrl and the plus key.
    let (lower, plus) = match lower.strip_suffix("++") {
        Some(l) => (l.to_string(), true),
        None if lower == "+" => (String::new(), true),
        None => (lower, false),
    };
    let mut out = Vec::new();
    let mut last = None;
    for word in lower.split('+').map(str::trim).filter(|w| !w.is_empty()) {
        let modifier = match word {
            "ctrl" | "control" => VK_CONTROL,
            "alt" => VK_MENU,
            "shift" => VK_SHIFT,
            "win" | "windows" | "super" => VK_LWIN,
            _ => {
                if last.is_some() {
                    return None;
                }
                last = Some(named(word)?);
                continue;
            }
        };
        if last.is_some() || out.contains(&modifier) {
            return None;
        }
        out.push(modifier);
    }
    if plus {
        last = Some((VK_ADD, false));
    }
    match last {
        Some((k, shift)) => {
            if shift && !out.contains(&VK_SHIFT) {
                out.push(VK_SHIFT);
            }
            out.push(k);
        }
        None if out == [VK_LWIN] => {}
        None => return None,
    }
    Some(out)
}

fn named(word: &str) -> Option<(VIRTUAL_KEY, bool)> {
    if let Some(n) = word.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        return (1..=24).contains(&n).then(|| (VIRTUAL_KEY(VK_F1.0 + n - 1), false));
    }
    let k = match word {
        "enter" | "return" => VK_RETURN,
        "esc" | "escape" => VK_ESCAPE,
        "tab" => VK_TAB,
        "space" | "spacebar" => VK_SPACE,
        "backspace" => VK_BACK,
        "delete" | "del" => VK_DELETE,
        "insert" | "ins" => VK_INSERT,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" | "page up" | "pgup" => VK_PRIOR,
        "pagedown" | "page down" | "pgdn" => VK_NEXT,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "printscreen" | "print screen" => VK_SNAPSHOT,
        "menu" => VK_APPS,
        "plus" => VK_ADD,
        "minus" => VK_OEM_MINUS,
        _ => {
            let mut c = word.encode_utf16();
            let (Some(c), None) = (c.next(), c.next()) else { return None };
            let r = unsafe { VkKeyScanW(c) };
            // The high byte says which modifiers this keyboard layout needs; only Shift is plain.
            return (r != -1 && r >> 8 & !1 == 0).then_some((VIRTUAL_KEY(r as u16 & 0xff), r >> 8 & 1 == 1));
        }
    };
    Some((k, false))
}

/// Keys that put something into a field, rather than move about or give a command that inserts nothing.
pub fn could_type(keys: &[VIRTUAL_KEY]) -> bool {
    !matches!(keys.last(), Some(&(VK_RETURN | VK_ESCAPE | VK_TAB | VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names() {
        assert_eq!(parse("ctrl+shift+s").unwrap(), [VK_CONTROL, VK_SHIFT, VIRTUAL_KEY(b'S' as u16)]);
        assert_eq!(parse(" Alt + F4 ").unwrap(), [VK_MENU, VK_F4]);
        assert_eq!(parse("ctrl++").unwrap(), [VK_CONTROL, VK_ADD]);
        assert_eq!(parse("win").unwrap(), [VK_LWIN]);
        for bad in ["", "ctrl", "ctrl+ctrl+a", "a+b", "s+ctrl", "f25", "hello", "ctrl+hello"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn points_land_on_the_same_pixel_on_any_layout_of_monitors() {
        for screen in [(0, 0, 1920, 1080), (-2560, -300, 4480, 1740), (0, 0, 5760, 2160)] {
            for i in 0..500 {
                let at = (screen.0 + i * (screen.2 - 1) / 499, screen.1 + i * (screen.3 - 1) / 499);
                let a = absolute(at, screen);
                let back = (screen.0 + (a.0 as i64 * screen.2 as i64 / 65536) as i32, screen.1 + (a.1 as i64 * screen.3 as i64 / 65536) as i32);
                assert_eq!(back, at, "{screen:?}");
            }
        }
    }

    #[test]
    fn everything_sent_carries_our_mark() {
        for i in [key(VK_A, false), key(VK_A, true), unicode(65, false), unicode(65, true)] {
            assert_eq!(unsafe { i.Anonymous.ki.dwExtraInfo }, deepdive_types::OWN_INPUT);
        }
        for i in [mouse(MOUSEEVENTF_LEFTDOWN, 0), mouse(MOUSEEVENTF_WHEEL, 120), to((5, 5)), release(&mouse(MOUSEEVENTF_LEFTDOWN, 0)).unwrap()] {
            assert_eq!(unsafe { i.Anonymous.mi.dwExtraInfo }, deepdive_types::OWN_INPUT);
        }
    }

    #[test]
    fn whatever_went_down_comes_up() {
        assert!(release(&key(VK_CONTROL, true)).is_none());
        assert!(release(&to((5, 5))).is_none());
        let up = release(&key(VK_CONTROL, false)).unwrap();
        assert!(unsafe { up.Anonymous.ki.dwFlags }.contains(KEYEVENTF_KEYUP));
        assert_eq!(unsafe { release(&mouse(MOUSEEVENTF_LEFTDOWN, 0)).unwrap().Anonymous.mi.dwFlags }, MOUSEEVENTF_LEFTUP);
    }
}
