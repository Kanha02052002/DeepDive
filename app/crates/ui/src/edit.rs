//! Windows' own text field in DeepDive's colours. Using the real one keeps spelling, input methods, the clipboard and
//! screen readers working.

use crate::shell::{own_input, pump, push, In};
use crate::text::{Font, Text};
use crate::theme::{Role, Theme};
use crate::win::{instance, wide};
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Accessibility::{CAccPropServices, IAccPropServices, Name_Property_GUID};
use windows::Win32::UI::Controls::{EM_GETPASSWORDCHAR, EM_GETSEL, EM_REPLACESEL, EM_SETMARGINS, EM_SETPASSWORDCHAR, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_MENU, VK_RETURN, VK_SHIFT, VK_TAB, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::*;

struct One {
    before: WNDPROC,
    hint: Vec<u16>,
    font: HFONT,
    /// Up and Down go to the list below it.
    arrows: bool,
}

struct Look {
    brush: HBRUSH,
    back: COLORREF,
    text: COLORREF,
    soft: COLORREF,
}

thread_local! {
    static ALL: RefCell<HashMap<isize, One>> = RefCell::default();
    static LOOK: RefCell<Option<Look>> = const { RefCell::new(None) };
}

pub fn colorref(c: [u8; 3]) -> COLORREF {
    COLORREF(c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16)
}

pub fn set_theme(t: &Theme) {
    let [back, text, soft] = [Role::Back, Role::Text, Role::Soft].map(|r| colorref(t.get(r)));
    LOOK.with_borrow_mut(|l| unsafe {
        if let Some(l) = l {
            let _ = DeleteObject(l.brush);
        }
        *l = Some(Look { brush: CreateSolidBrush(back), back, text, soft });
    });
    // Those already open would keep the old colours until something is typed.
    ALL.with_borrow(|a| a.keys().for_each(|h| unsafe {
        let _ = InvalidateRect(HWND(*h as _), None, true);
    }));
}

/// The answer to `WM_CTLCOLOREDIT`.
pub fn colours(dc: WPARAM) -> LRESULT {
    LOOK.with_borrow(|l| {
        let Some(l) = l else { return LRESULT(0) };
        unsafe {
            SetTextColor(HDC(dc.0 as _), l.text);
            SetBkColor(HDC(dc.0 as _), l.back);
        }
        LRESULT(l.brush.0 as isize)
    })
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Longer text moves along inside.
    Line,
    /// Longer text goes on in the next line, so all of it can be read; `lines` says how tall the field has to be.
    Whole,
    Secret,
}

pub fn make(parent: HWND, hint: &str, name: &str, kind: Kind) -> windows::core::Result<HWND> {
    let secret = kind == Kind::Secret;
    let style = WS_CHILD
        | WS_VISIBLE
        | WINDOW_STYLE(match kind {
            Kind::Line => ES_AUTOHSCROLL,
            Kind::Whole => ES_MULTILINE | ES_AUTOVSCROLL,
            Kind::Secret => ES_AUTOHSCROLL | ES_PASSWORD,
        } as u32);
    unsafe {
        let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), None, style, 0, 0, 10, 10, parent, None, instance(), None)?;
        SendMessageW(h, EM_SETMARGINS, WPARAM(3), LPARAM(0));
        if secret {
            SendMessageW(h, EM_SETPASSWORDCHAR, WPARAM('•' as usize), LPARAM(0));
        }
        let before = SetWindowLongPtrW(h, GWLP_WNDPROC, proc as *const () as isize);
        let before = std::mem::transmute::<isize, WNDPROC>(before);
        ALL.with_borrow_mut(|a| a.insert(h.0 as isize, One { before, hint: hint.encode_utf16().collect(), font: HFONT::default(), arrows: false }));
        if let Ok(p) = CoCreateInstance::<_, IAccPropServices>(&CAccPropServices, None, CLSCTX_INPROC_SERVER) {
            let _ = p.SetHwndPropStr(h, OBJID_CLIENT.0 as u32, 0, Name_Property_GUID, PCWSTR(wide(name).as_ptr()));
        }
        Ok(h)
    }
}

/// Hands Up and Down over like Enter, for a field with a list below it.
pub fn give_arrows(h: HWND) {
    ALL.with_borrow_mut(|a| {
        if let Some(o) = a.get_mut(&(h.0 as isize)) {
            o.arrows = true;
        }
    });
}

pub fn set_font(h: HWND, font: Font) {
    let f = Text::make_font(font);
    unsafe { SendMessageW(h, WM_SETFONT, WPARAM(f.0 as usize), LPARAM(1)) };
    let old = ALL.with_borrow_mut(|a| a.get_mut(&(h.0 as isize)).map(|o| std::mem::replace(&mut o.font, f)));
    if let Some(old) = old {
        unsafe {
            let _ = DeleteObject(old);
        }
    }
}

pub fn text(h: HWND) -> String {
    unsafe {
        let mut b = vec![0u16; GetWindowTextLengthW(h) as usize + 1];
        let n = GetWindowTextW(h, &mut b) as usize;
        // Every field holds one line of text, however many it is shown in; pasted line ends count as spaces.
        let s = String::from_utf16_lossy(&b[..n]);
        if s.contains(['\r', '\n']) { s.split(['\r', '\n']).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ") } else { s }
    }
}

/// In how many lines the text stands at the field's present width.
pub fn lines(h: HWND) -> u32 {
    unsafe { SendMessageW(h, windows::Win32::UI::Controls::EM_GETLINECOUNT, WPARAM(0), LPARAM(0)).0.max(1) as u32 }
}

/// The text the way Windows broke it into lines.
pub fn broken(h: HWND) -> Vec<String> {
    use windows::Win32::UI::Controls::EM_LINEINDEX;
    let all: Vec<u16> = text(h).encode_utf16().collect();
    let from = |n: u32| match unsafe { SendMessageW(h, EM_LINEINDEX, WPARAM(n as usize), LPARAM(0)).0 } {
        at if at >= 0 && n < lines(h) => (at as usize).min(all.len()),
        _ => all.len(),
    };
    (0..lines(h)).map(|n| String::from_utf16_lossy(&all[if n == 0 { 0 } else { from(n) }..from(n + 1)]).trim_end().to_string()).collect()
}

/// Scrolls back to the first line, after a field has grown to hold everything.
pub fn to_top(h: HWND) {
    use windows::Win32::UI::Controls::{EM_GETFIRSTVISIBLELINE, EM_LINESCROLL};
    unsafe {
        let first = SendMessageW(h, EM_GETFIRSTVISIBLELINE, WPARAM(0), LPARAM(0)).0;
        if first > 0 {
            SendMessageW(h, EM_LINESCROLL, WPARAM(0), LPARAM(-first));
        }
    }
}

pub fn set(h: HWND, s: &str) {
    unsafe {
        let _ = SetWindowTextW(h, PCWSTR(wide(s).as_ptr()));
        let n = s.encode_utf16().count();
        SendMessageW(h, windows::Win32::UI::Controls::EM_SETSEL, WPARAM(n), LPARAM(n as isize));
        let _ = InvalidateRect(h, None, true);
    }
}

/// Shows the text from its beginning, unless someone is typing there. A box keeps the scrolling it had when it was smaller.
pub fn from_start(h: HWND) {
    use windows::Win32::UI::{Controls::{EM_SCROLLCARET, EM_SETSEL}, Input::KeyboardAndMouse::GetFocus};
    unsafe {
        if GetFocus() != h {
            SendMessageW(h, EM_SETSEL, WPARAM(0), LPARAM(0));
            SendMessageW(h, EM_SCROLLCARET, WPARAM(0), LPARAM(0));
        }
    }
}

/// Overwrites memory in a way the compiler may not leave out.
pub fn wipe<T: Copy + Default>(b: &mut [T]) {
    for v in b {
        unsafe { std::ptr::write_volatile(v, T::default()) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Hands what a secret field holds to `f` and then removes every copy made on the way, including the field's own.
pub fn take_secret<T>(h: HWND, f: impl FnOnce(&str) -> T) -> T {
    unsafe {
        let n = GetWindowTextLengthW(h).max(0) as usize;
        let mut units = vec![0u16; n + 1];
        let n = GetWindowTextW(h, &mut units) as usize;
        let mut bytes = vec![0u8; n * 3 + 4]; // allocated once, so growing leaves no copy behind
        let mut len = 0;
        for c in char::decode_utf16(units[..n].iter().copied()).map(|c| c.unwrap_or('\u{FFFD}')) {
            len += c.encode_utf8(&mut bytes[len..]).len();
        }
        let out = f(std::str::from_utf8(&bytes[..len]).unwrap_or("").trim());
        wipe(&mut units);
        wipe(&mut bytes);
        let cover = wide(&"*".repeat(n));
        let _ = SetWindowTextW(h, PCWSTR(cover.as_ptr()));
        let _ = SetWindowTextW(h, w!(""));
        SendMessageW(h, EM_EMPTYUNDOBUFFER, WPARAM(0), LPARAM(0));
        out
    }
}

const EM_EMPTYUNDOBUFFER: u32 = 0x00CD;

/// Where the word before `at` begins, or the one after it ends: spaces next to the cursor, then letters or marks.
fn word_edge(units: &[u16], at: usize, back: bool) -> usize {
    let kind = |u: u16| match char::from_u32(u as u32) {
        Some(c) if c.is_whitespace() => 0,
        Some(c) if !c.is_alphanumeric() && c != '_' && c != '\'' && c.is_ascii() => 1,
        _ => 2, // letters, and halves of characters that take two units
    };
    let (mut at, mut run) = (at.min(units.len()), 0);
    loop {
        let next = if back { at.checked_sub(1) } else { Some(at).filter(|a| *a < units.len()) };
        let Some(k) = next.map(|i| kind(units[i])) else { return at };
        if run != 0 && k != run {
            return at;
        }
        run = k;
        at = if back { at - 1 } else { at + 1 };
    }
}

/// Ctrl+Backspace and Ctrl+Delete. Windows' field has neither: it writes a square for the first.
fn remove_word(h: HWND, back: bool) {
    unsafe {
        let (mut from, mut to) = (0u32, 0u32);
        SendMessageW(h, EM_GETSEL, WPARAM(&mut from as *mut u32 as usize), LPARAM(&mut to as *mut u32 as isize));
        if from == to {
            let len = GetWindowTextLengthW(h).max(0) as usize;
            // In a secret everything on that side goes: where its words end is nobody's business.
            let edge = if SendMessageW(h, EM_GETPASSWORDCHAR, WPARAM(0), LPARAM(0)).0 != 0 {
                if back { 0 } else { len }
            } else {
                let mut units = vec![0u16; len + 1];
                let n = GetWindowTextW(h, &mut units) as usize;
                word_edge(&units[..n], from as usize, back)
            };
            SendMessageW(h, EM_SETSEL, WPARAM((from as usize).min(edge)), LPARAM((from as usize).max(edge) as isize));
        }
        // It can be undone with Ctrl+Z.
        SendMessageW(h, EM_REPLACESEL, WPARAM(1), LPARAM(w!("").as_ptr() as isize));
        if GetWindowTextLengthW(h) == 0 {
            let _ = InvalidateRect(h, None, true);
        }
    }
}

extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    let special = |k: usize| [VK_RETURN, VK_ESCAPE, VK_TAB].iter().any(|v| v.0 as usize == k);
    let arrow = |k: usize| (k == VK_UP.0 as usize || k == VK_DOWN.0 as usize) && ALL.with_borrow(|a| a.get(&(h.0 as isize)).is_some_and(|o| o.arrows));
    match m {
        // What DeepDive types into other programs is never an answer to DeepDive.
        WM_KEYDOWN if (special(wp.0) || arrow(wp.0)) && own_input() => return LRESULT(0),
        WM_KEYDOWN if special(wp.0) || arrow(wp.0) => {
            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            push(In::EditKey(h.0 as isize, wp.0 as u16, shift));
            pump();
            return LRESULT(0);
        }
        // With Alt it is AltGr, which writes letters on many keyboards.
        WM_KEYDOWN if unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 && GetKeyState(VK_MENU.0 as i32) >= 0 } => match wp.0 {
            0x41 => {
                unsafe { SendMessageW(h, EM_SETSEL, WPARAM(0), LPARAM(-1)) };
                return LRESULT(0);
            }
            k if k == VK_BACK.0 as usize || k == VK_DELETE.0 as usize => {
                remove_word(h, k == VK_BACK.0 as usize);
                return LRESULT(0);
            }
            _ => {}
        },
        WM_CHAR if matches!(wp.0, 9 | 13 | 27) => return LRESULT(0), // or it would beep
        // What Ctrl+A and Ctrl+Backspace leave behind as characters.
        WM_CHAR if matches!(wp.0, 1 | 0x7F) => return LRESULT(0),
        _ => {}
    }
    let Some(before) = ALL.with_borrow(|a| a.get(&(h.0 as isize)).map(|o| o.before)) else {
        return unsafe { DefWindowProcW(h, m, wp, l) };
    };
    // An empty field draws its ground and its hint in one go, so that it never stands there blank in between.
    if wp.0 == 0 && m == WM_PAINT && hint(h) {
        return LRESULT(0);
    }
    if m == WM_ERASEBKGND && unsafe { GetWindowTextLengthW(h) } == 0 {
        return LRESULT(1);
    }
    let r = unsafe { CallWindowProcW(before, h, m, wp, l) };
    match m {
        // The hint comes and goes with the first character.
        WM_CHAR | WM_PASTE | WM_CLEAR | WM_CUT | WM_UNDO if unsafe { GetWindowTextLengthW(h) } < 2 => unsafe {
            let _ = InvalidateRect(h, None, true);
        },
        WM_KILLFOCUS => {
            push(In::EditLeft(h.0 as isize));
            pump();
        }
        WM_NCDESTROY => {
            if let Some(o) = ALL.with_borrow_mut(|a| a.remove(&(h.0 as isize))) {
                unsafe {
                    let _ = DeleteObject(o.font);
                }
            }
        }
        _ => {}
    }
    r
}

fn hint(h: HWND) -> bool {
    if unsafe { GetWindowTextLengthW(h) } > 0 {
        return false;
    }
    ALL.with_borrow(|a| {
        let (Some(o), Some(soft)) = (a.get(&(h.0 as isize)), LOOK.with_borrow(|l| l.as_ref().map(|l| l.soft))) else { return false };
        unsafe {
            let mut r = RECT::default();
            let _ = GetClientRect(h, &mut r);
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            let mem = CreateCompatibleDC(dc);
            let sheet = CreateCompatibleBitmap(dc, r.right.max(1), r.bottom.max(1));
            let (was, font) = (SelectObject(mem, sheet), SelectObject(mem, o.font));
            FillRect(mem, &r, HBRUSH(colours(WPARAM(mem.0 as usize)).0 as *mut _));
            SetTextColor(mem, soft);
            SetBkMode(mem, TRANSPARENT);
            let _ = TextOutW(mem, 1, 0, &o.hint);
            let _ = BitBlt(dc, 0, 0, r.right, r.bottom, mem, 0, 0, SRCCOPY);
            SelectObject(mem, font);
            SelectObject(mem, was);
            let _ = DeleteObject(sheet);
            let _ = DeleteDC(mem);
            let _ = EndPaint(h, &ps);
        }
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_handed_over_once_and_then_gone() {
        unsafe {
            // A hidden field of the test's own; nothing appears on screen.
            let style = WINDOW_STYLE(ES_PASSWORD as u32);
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), None, style, 0, 0, 10, 10, HWND_MESSAGE, None, instance(), None).unwrap();
            let _ = SetWindowTextW(h, w!("  test-é-123 "));
            assert_eq!(take_secret(h, |s| s.to_string()), "test-é-123");
            assert_eq!(GetWindowTextLengthW(h), 0);
            assert_eq!(take_secret(h, |s| s.len()), 0);
            let _ = DestroyWindow(h);
        }
        let mut b = [7u8; 9];
        wipe(&mut b);
        assert_eq!(b, [0; 9]);
    }

    #[test]
    fn the_usual_shortcuts_work_in_every_field() {
        use windows::Win32::UI::Input::KeyboardAndMouse::SetKeyboardState;
        // Only this thread's own idea of the keyboard changes; no key is sent to anything.
        let held = std::cell::Cell::new([0u8; 256]);
        let hold = |control: bool, alt: bool| {
            let mut keys = [0u8; 256];
            keys[VK_CONTROL.0 as usize] = if control { 0x80 } else { 0 };
            keys[VK_MENU.0 as usize] = if alt { 0x80 } else { 0 };
            held.set(keys);
        };
        // Set again for each key, because typing on the real keyboard meanwhile puts the real state back.
        let press = |h: HWND, k: u16, char: usize| unsafe {
            SetKeyboardState(&held.get()).unwrap();
            SendMessageW(h, WM_KEYDOWN, WPARAM(k as usize), LPARAM(1));
            SendMessageW(h, WM_CHAR, WPARAM(char), LPARAM(1));
        };
        for kind in [Kind::Line, Kind::Whole, Kind::Secret] {
            let h = make(HWND_MESSAGE, "", "Field", kind).unwrap();
            set_font(h, Font { px: 14, ..Default::default() });
            hold(true, false);
            if kind != Kind::Secret {
                set(h, "can you search, for cafés  ");
                for want in ["can you search, for ", "can you search, ", "can you search", "can you ", "can ", "", ""] {
                    press(h, VK_BACK.0, 0x7F);
                    assert_eq!(text(h), want);
                }
                set(h, "red shoes");
                unsafe { SendMessageW(h, EM_SETSEL, WPARAM(0), LPARAM(0)) };
                unsafe {
                    SetKeyboardState(&held.get()).unwrap();
                    SendMessageW(h, WM_KEYDOWN, WPARAM(VK_DELETE.0 as usize), LPARAM(1))
                };
                assert_eq!(text(h), " shoes");
                unsafe { SendMessageW(h, WM_UNDO, WPARAM(0), LPARAM(0)) };
                assert_eq!(text(h), "red shoes");
            }
            // All of it is chosen, so the next key replaces it.
            set(h, "one two");
            press(h, 0x41, 1);
            hold(false, false);
            press(h, 0x58, 'x' as usize);
            assert_eq!(text(h), "x");
            hold(true, false);
            set(h, "secret words here");
            press(h, 0x41, 1);
            press(h, VK_BACK.0, 0x7F);
            assert_eq!(text(h), "", "with something chosen, only that goes");
            if kind == Kind::Secret {
                set(h, "secret words here");
                press(h, VK_BACK.0, 0x7F);
                assert_eq!(text(h), "", "and it does not tell where a word ends");
            }
            // AltGr+A is a letter on some keyboards.
            hold(true, true);
            set(h, "zl");
            press(h, 0x41, 'ą' as usize);
            assert_eq!(text(h), "zlą");
            hold(false, false);
            let _ = unsafe { DestroyWindow(h) };
        }
    }

    #[test]
    fn a_long_name_can_be_read_whole() {
        const NAME: &str = "nvidia/nemotron-3.5-super-vl:free";
        unsafe {
            // Hidden fields of the test's own; nothing appears on screen.
            let kind = |k| make(HWND_MESSAGE, "", "Model", k).unwrap();
            let (whole, line) = (kind(Kind::Whole), kind(Kind::Line));
            for h in [whole, line] {
                set_font(h, Font { px: 14, ..Default::default() });
                let _ = SetWindowPos(h, None, 0, 0, 120, 19, SWP_NOZORDER | SWP_NOACTIVATE);
                set(h, NAME);
                assert_eq!(text(h), NAME, "how it is shown changes nothing about what it is");
            }
            let n = lines(whole);
            assert!((2..=3).contains(&n), "{n}");
            assert_eq!(lines(line), 1);
            // Made as tall as it says, nothing is out of sight, wherever the cursor is.
            let _ = SetWindowPos(whole, None, 0, 0, 120, 19 * n as i32, SWP_NOZORDER | SWP_NOACTIVATE);
            to_top(whole);
            assert_eq!(SendMessageW(whole, windows::Win32::UI::Controls::EM_GETFIRSTVISIBLELINE, WPARAM(0), LPARAM(0)).0, 0);
            let _ = SetWindowPos(whole, None, 0, 0, 600, 19, SWP_NOZORDER | SWP_NOACTIVATE);
            assert_eq!(lines(whole), 1, "it shrinks again with room");
            let _ = SetWindowTextW(whole, w!("notepad,\r\noutlook"));
            assert_eq!(text(whole), "notepad, outlook");
            let _ = (DestroyWindow(whole), DestroyWindow(line));
        }
    }
}
