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
use windows::Win32::UI::Controls::{EM_SETMARGINS, EM_SETPASSWORDCHAR};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_TAB, VK_UP};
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

pub fn make(parent: HWND, hint: &str, name: &str, secret: bool) -> windows::core::Result<HWND> {
    let mut style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
    if secret {
        style |= WINDOW_STYLE(ES_PASSWORD as u32);
    }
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
        String::from_utf16_lossy(&b[..n])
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
        WM_CHAR if matches!(wp.0, 9 | 13 | 27) => return LRESULT(0), // or it would beep
        _ => {}
    }
    let Some(before) = ALL.with_borrow(|a| a.get(&(h.0 as isize)).map(|o| o.before)) else {
        return unsafe { DefWindowProcW(h, m, wp, l) };
    };
    let r = unsafe { CallWindowProcW(before, h, m, wp, l) };
    match m {
        WM_PAINT => hint(h),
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

fn hint(h: HWND) {
    if unsafe { GetWindowTextLengthW(h) } > 0 {
        return;
    }
    ALL.with_borrow(|a| {
        let (Some(o), Some(soft)) = (a.get(&(h.0 as isize)), LOOK.with_borrow(|l| l.as_ref().map(|l| l.soft))) else { return };
        unsafe {
            let dc = GetDC(h);
            let old = SelectObject(dc, o.font);
            SetTextColor(dc, soft);
            SetBkMode(dc, TRANSPARENT);
            let _ = TextOutW(dc, 1, 0, &o.hint);
            SelectObject(dc, old);
            ReleaseDC(h, dc);
        }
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
}
