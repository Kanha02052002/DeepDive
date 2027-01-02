//! Windows' own text field in DeepDive's colours. Using the real one keeps spelling, input methods, the clipboard and
//! screen readers working.

use crate::cursor::{self, Block};
use crate::shell::{own_input, pump, push, In};
use crate::text::{Font, Text};
use crate::theme::{Role, Theme};
use crate::win::{instance, wide};
use std::cell::{Cell, RefCell};
use std::time::Instant;
use std::collections::HashMap;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Accessibility::{CAccPropServices, IAccPropServices, Name_Property_GUID};
use windows::Win32::UI::Controls::{EM_GETPASSWORDCHAR, EM_GETSEL, EM_POSFROMCHAR, EM_SCROLLCARET, EM_REPLACESEL, EM_SETMARGINS, EM_SETPASSWORDCHAR, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, GetKeyState, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_MENU, VK_RETURN, VK_SHIFT, VK_TAB, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::*;

struct One {
    before: WNDPROC,
    hint: Vec<u16>,
    font: HFONT,
    /// Up and Down go to the list below it.
    arrows: bool,
    /// It has the keyboard.
    focused: bool,
    /// The height of a line of its font.
    line: i32,
    block: Block,
    /// When the block last moved; nothing while it rests.
    ticked: Option<Instant>,
    /// What the block covered when it was last drawn.
    drawn: Option<(i32, i32, i32, i32)>,
}

/// The timer that moves the block.
const MOVES: usize = 0xB10C;

struct Look {
    brush: HBRUSH,
    back: COLORREF,
    text: COLORREF,
    soft: COLORREF,
    block: COLORREF,
}

thread_local! {
    static ALL: RefCell<HashMap<isize, One>> = RefCell::default();
    static LOOK: RefCell<Option<Look>> = const { RefCell::new(None) };
    static MOTION: Cell<bool> = const { Cell::new(true) };
}

/// Whether the cursor may move and wave.
pub fn set_motion(on: bool) {
    MOTION.set(on);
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
        *l = Some(Look { brush: CreateSolidBrush(back), back, text, soft, block: colorref(t.mark()) });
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
        ALL.with_borrow_mut(|a| a.insert(h.0 as isize, One { before, hint: hint.encode_utf16().collect(), font: HFONT::default(), arrows: false, focused: false, line: 16, block: Block::default(), ticked: None, drawn: None }));
        if let Ok(p) = CoCreateInstance::<_, IAccPropServices>(&CAccPropServices, None, CLSCTX_INPROC_SERVER) {
            let _ = p.SetHwndPropStr(h, OBJID_CLIENT.0 as u32, 0, Name_Property_GUID, PCWSTR(wide(name).as_ptr()));
        }
        Ok(h)
    }
}

fn with_font<T>(h: HWND, f: HFONT, what: impl FnOnce(HDC) -> T) -> T {
    unsafe {
        let dc = GetDC(h);
        let was = SelectObject(dc, f);
        let out = what(dc);
        SelectObject(dc, was);
        ReleaseDC(h, dc);
        out
    }
}

/// Where the cursor belongs, and whether a letter stands there: right after the letter before it. Windows says something else at the end of a full line.
fn caret(h: HWND, font: HFONT) -> (i32, i32, bool) {
    unsafe {
        let len = GetWindowTextLengthW(h).max(0) as usize;
        if len == 0 {
            return (0, 0, false);
        }
        let place = |i: usize| match SendMessageW(h, EM_POSFROMCHAR, WPARAM(i), LPARAM(0)).0 {
            -1 => None,
            p => Some(((p & 0xFFFF) as i16 as i32, (p >> 16 & 0xFFFF) as i16 as i32)),
        };
        let mut units = vec![0u16; len + 1];
        let n = GetWindowTextW(h, &mut units) as usize;
        let after = |i: usize| {
            if i < n {
                return place(i);
            }
            // Of the last letter, which may take two units, only the beginning is known.
            let from = if n > 1 && (0xDC00..0xE000).contains(&units[n - 1]) { n - 2 } else { n - 1 };
            let (x, y) = place(from)?;
            let secret = SendMessageW(h, EM_GETPASSWORDCHAR, WPARAM(0), LPARAM(0)).0 as u16;
            let last = if secret != 0 { vec![secret] } else { units[from..n].to_vec() };
            let wide = with_font(h, font, |dc| {
                let mut s = SIZE::default();
                let _ = GetTextExtentPoint32W(dc, &last, &mut s);
                s.cx
            });
            Some((x + wide, y))
        };
        let (mut from, mut to) = (0u32, 0u32);
        SendMessageW(h, EM_GETSEL, WPARAM(&mut from as *mut u32 as usize), LPARAM(&mut to as *mut u32 as isize));
        let (a, b) = (after(from as usize), after(to as usize));
        wipe(&mut units);
        let mut now = POINT::default();
        let _ = GetCaretPos(&mut now);
        // With something chosen it is at one of the two ends.
        let far = |p: (i32, i32)| (p.0 - now.x).abs() + 4 * (p.1 - now.y).abs();
        match (a, b) {
            (Some(a), Some(b)) if from != to && far(a) < far(b) => (a.0, a.1, true),
            (_, Some(b)) => (b.0, b.1, (to as usize) < n),
            _ => (now.x, now.y, false),
        }
    }
}

/// Sends the block to where the cursor is now.
fn follow(h: HWND, typed: bool) {
    let Some(font) = ALL.with_borrow(|a| a.get(&(h.0 as isize)).map(|o| o.font)) else { return };
    let (x, y, over) = caret(h, font);
    ALL.with_borrow_mut(|a| {
        if let Some(o) = a.get_mut(&(h.0 as isize)) {
            o.block.go(x, y, o.line, over, MOTION.get());
            if typed {
                o.block.touch();
            }
        }
    });
    wake(h);
}

/// Moves the block for as long as there is something to move.
fn wake(h: HWND) {
    let go = ALL.with_borrow_mut(|a| a.get_mut(&(h.0 as isize)).is_some_and(|o| o.block.moves() && o.ticked.is_none() && { o.ticked = Some(Instant::now()); true }));
    unsafe {
        if go {
            SetTimer(h, MOVES, 10, None);
        }
    }
    spoil(h);
}

/// Has the block drawn anew: where it was and where it is.
fn spoil(h: HWND) {
    let Some(rects) = ALL.with_borrow(|a| a.get(&(h.0 as isize)).map(|o| [o.drawn, o.block.bounds()])) else { return };
    for r in rects.into_iter().flatten() {
        let _ = unsafe { InvalidateRect(h, Some(&RECT { left: r.0, top: r.1, right: r.2, bottom: r.3 }), false) };
    }
}

fn tick(h: HWND) {
    let moves = ALL.with_borrow_mut(|a| {
        a.get_mut(&(h.0 as isize)).is_some_and(|o| {
            let now = Instant::now();
            let dt = o.ticked.replace(now).map_or(0.0, |t| (now - t).as_secs_f32());
            let on = o.block.tick(dt.min(0.05));
            if !on {
                o.ticked = None;
            }
            on
        })
    });
    if !moves {
        let _ = unsafe { KillTimer(h, MOVES) };
    }
    spoil(h);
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
    let line = with_font(h, f, |dc| unsafe {
        let mut t = TEXTMETRICW::default();
        let _ = GetTextMetricsW(dc, &mut t);
        t.tmHeight.max(1)
    });
    // Room for the cursor after the last letter. Without it Windows lets it stand on that letter.
    unsafe { SendMessageW(h, EM_SETMARGINS, WPARAM(2), LPARAM((cursor::width(line) as isize) << 16)) };
    let old = ALL.with_borrow_mut(|a| {
        a.get_mut(&(h.0 as isize)).map(|o| {
            o.line = line;
            std::mem::replace(&mut o.font, f)
        })
    });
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
    match m {
        // The ground, the letters and the cursor are drawn in one go, so that nothing is ever missing in between.
        WM_PAINT if wp.0 == 0 => {
            unsafe {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                paint(h, dc, before);
                let _ = EndPaint(h, &ps);
            }
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER if wp.0 == MOVES => {
            tick(h);
            return LRESULT(0);
        }
        _ => {}
    }
    if matches!(m, WM_SETFOCUS | WM_KILLFOCUS) {
        ALL.with_borrow_mut(|a| {
            if let Some(o) = a.get_mut(&(h.0 as isize)) {
                o.focused = m == WM_SETFOCUS;
            }
        });
    }
    let has_it = || ALL.with_borrow(|a| a.get(&(h.0 as isize)).is_some_and(|o| o.focused));
    let r = unsafe { CallWindowProcW(before, h, m, wp, l) };
    match m {
        WM_SETFOCUS | WM_SETFONT if m == WM_SETFOCUS || has_it() => {
            // Windows keeps its own thin cursor, which magnifiers follow; a new one is out of sight until someone shows it.
            unsafe {
                let mut p = POINT::default();
                let _ = GetCaretPos(&mut p);
                let _ = CreateCaret(h, None, 1, 1);
                let _ = SetCaretPos(p.x, p.y);
                let _ = InvalidateRect(h, None, false);
            }
            follow(h, false);
        }
        WM_KILLFOCUS => {
            ALL.with_borrow_mut(|a| {
                if let Some(o) = a.get_mut(&(h.0 as isize)) {
                    o.block.leave();
                }
            });
            wake(h);
            let _ = unsafe { InvalidateRect(h, None, false) };
        }
        WM_CHAR | WM_PASTE | WM_CUT | WM_CLEAR | WM_UNDO | EM_REPLACESEL | WM_SETTEXT if has_it() => follow(h, true),
        WM_KEYDOWN | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_SIZE | WM_MOUSEWHEEL | EM_SETSEL | EM_SCROLLCARET if has_it() => follow(h, false),
        WM_MOUSEMOVE if wp.0 & 1 == 1 && has_it() => follow(h, false),
        _ => {}
    }
    // Windows' field writes on the screen by itself for some of these, over the cursor, so all of it is drawn at once again.
    // Telling it to hold still (WM_SETREDRAW) would hide the field from screen readers for that moment.
    if matches!(m, WM_CHAR | WM_KEYDOWN | WM_PASTE | WM_CUT | WM_CLEAR | WM_UNDO | EM_REPLACESEL | EM_SETSEL) && has_it() {
        unsafe {
            let _ = InvalidateRect(h, None, false);
            let _ = UpdateWindow(h);
        }
    }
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

/// The whole field: its ground, its letters or its hint, and the cursor.
unsafe fn paint(h: HWND, dc: HDC, before: WNDPROC) {
    let mut r = RECT::default();
    let _ = GetClientRect(h, &mut r);
    let (wide, high) = (r.right.max(1), r.bottom.max(1));
    let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: wide, biHeight: -high, biPlanes: 1, biBitCount: 32, ..Default::default() };
    let mut bits = std::ptr::null_mut();
    let mem = CreateCompatibleDC(dc);
    let Ok(sheet) = CreateDIBSection(mem, &BITMAPINFO { bmiHeader: head, ..Default::default() }, DIB_RGB_COLORS, &mut bits, None, 0) else {
        let _ = DeleteDC(mem);
        return;
    };
    let was = SelectObject(mem, sheet);
    FillRect(mem, &r, HBRUSH(colours(WPARAM(mem.0 as usize)).0 as *mut _));
    if GetWindowTextLengthW(h) > 0 {
        CallWindowProcW(before, h, WM_PRINTCLIENT, WPARAM(mem.0 as usize), LPARAM(PRF_CLIENT as isize));
    }
    let bgr = |c: COLORREF| [(c.0 >> 16) as u8, (c.0 >> 8) as u8, c.0 as u8];
    let empty = GetWindowTextLengthW(h) == 0;
    ALL.with_borrow_mut(|a| LOOK.with_borrow(|l| {
        let (Some(o), Some(l)) = (a.get_mut(&(h.0 as isize)), l) else { return };
        if empty {
            let font = SelectObject(mem, o.font);
            SetTextColor(mem, l.soft);
            SetBkMode(mem, TRANSPARENT);
            // Beside the cursor, not under it.
            let from = if o.focused { cursor::width(o.line) + 3 } else { 1 };
            let _ = TextOutW(mem, from, 0, &o.hint);
            SelectObject(mem, font);
        }
        let _ = GdiFlush();
        let pixels = std::slice::from_raw_parts_mut(bits as *mut [u8; 4], wide as usize * high as usize);
        cursor::draw(pixels, wide as usize, &o.block, bgr(l.back), bgr(l.text), bgr(l.block));
        o.drawn = o.block.bounds();
    }));
    let _ = BitBlt(dc, 0, 0, wide, high, mem, 0, 0, SRCCOPY);
    SelectObject(mem, was);
    let _ = DeleteObject(sheet);
    let _ = DeleteDC(mem);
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

    /// A window far outside every screen, that never takes the keyboard: Windows draws nothing for one that is not shown.
    fn stand() -> HWND {
        extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
            if m == WM_CTLCOLOREDIT { colours(wp) } else { unsafe { DefWindowProcW(h, m, wp, l) } }
        }
        unsafe {
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance(), lpszClassName: w!("DeepDiveStand"), ..Default::default() });
            let h = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("DeepDiveStand"), None, WS_POPUP, -9000, -9000, 700, 400, None, None, instance(), None).unwrap();
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            h
        }
    }

    /// Draws a field the way it is on screen and gives its pixels, as blue, green, red.
    fn picture(h: HWND, wide: i32, high: i32) -> Vec<[u8; 4]> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: wide, biHeight: -high, biPlanes: 1, biBitCount: 32, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            let sheet = CreateDIBSection(dc, &BITMAPINFO { bmiHeader: head, ..Default::default() }, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let was = SelectObject(dc, sheet);
            let before = ALL.with_borrow(|a| a[&(h.0 as isize)].before);
            paint(h, dc, before);
            let _ = GdiFlush();
            let out = std::slice::from_raw_parts(bits as *const [u8; 4], (wide * high) as usize).to_vec();
            SelectObject(dc, was);
            let _ = (DeleteObject(sheet), DeleteDC(dc));
            out
        }
    }

    #[test]
    fn the_cursor_stands_after_the_last_letter_and_never_on_it() {
        set_theme(&Theme::default());
        set_motion(false);
        let stand = stand();
        for (kind, px, wide) in [(Kind::Line, 16, 200), (Kind::Line, 33, 300), (Kind::Secret, 16, 200), (Kind::Whole, 16, 200)] {
            let h = make(stand, "Ask", "Field", kind).unwrap();
            set_font(h, Font { px, ..Default::default() });
            let line = ALL.with_borrow(|a| a[&(h.0 as isize)].line);
            let high = line * if kind == Kind::Whole { 5 } else { 1 };
            unsafe {
                let _ = SetWindowPos(h, None, 0, 0, wide, high, SWP_NOZORDER | SWP_NOACTIVATE);
                SendMessageW(h, WM_SETFOCUS, WPARAM(0), LPARAM(0));
            }
            let bounds = || ALL.with_borrow(|a| a[&(h.0 as isize)].block.bounds().unwrap());
            assert!(bounds().0 <= 2, "at the start of an empty field");
            let mut last = 0;
            // Far more than fits, so that it has to move along or go on below.
            for c in "can you open the chat and send a message to say Good night, Anna mia".chars() {
                unsafe { SendMessageW(h, WM_CHAR, WPARAM(c as usize), LPARAM(1)) };
                let b = bounds();
                assert!(b.0 >= 0 && b.2 <= wide && b.1 >= 0 && b.3 <= high, "all of it is in the field: {b:?} of {wide} by {high}, {kind}", kind = px);
                // Without the block there is nothing where it stands.
                let shown = picture(h, wide, high);
                let kept = ALL.with_borrow_mut(|a| std::mem::take(&mut a.get_mut(&(h.0 as isize)).unwrap().block));
                let bare = picture(h, wide, high);
                ALL.with_borrow_mut(|a| a.get_mut(&(h.0 as isize)).unwrap().block = kept);
                let ground = bare[(high * wide - 1) as usize];
                let under = (b.1..b.3).flat_map(|y| (b.0..b.2).map(move |x| (y * wide + x) as usize)).filter(|i| bare[*i][..3] != ground[..3]).count();
                assert_eq!(under, 0, "a letter is under it after {:?}", text(h));
                assert!(shown.iter().zip(&bare).any(|(a, b)| a != b), "it can be seen");
                if c != ' ' && kind != Kind::Whole {
                    // It stands close to the last letter, not somewhere behind.
                    let ink = (0..wide).rev().find(|x| (0..high).any(|y| bare[(y * wide + x) as usize][..3] != ground[..3])).unwrap();
                    assert!((0..=5).contains(&(b.0 - ink)), "{} after the last letter", b.0 - ink);
                }
                last = b.2;
            }
            assert!(last > 0);
            // In the middle it goes to the letter there.
            unsafe { SendMessageW(h, EM_SETSEL, WPARAM(0), LPARAM(0)) };
            assert!(bounds().0 <= 2 && bounds().1 <= line);
            unsafe { SendMessageW(h, WM_KILLFOCUS, WPARAM(0), LPARAM(0)) };
            assert!(ALL.with_borrow(|a| a[&(h.0 as isize)].block.bounds().is_none()));
            let _ = unsafe { DestroyWindow(h) };
        }
        set_motion(true);
        let _ = unsafe { DestroyWindow(stand) };
    }

    /// Writes how it looks and moves to `DEEPDIVE_FILM`: rows of frames while a letter is typed, 16 ms apart.
    #[test]
    #[ignore = "makes a picture for people to look at"]
    fn film() {
        let to = std::env::var("DEEPDIVE_FILM").unwrap();
        set_motion(true);
        let stand = stand();
        let (wide, high, k) = (250, 24, 3usize);
        let mut rows: Vec<Vec<[u8; 4]>> = vec![];
        for light in [false, true] {
            set_theme(&if light { Theme::light() } else { Theme::default() });
            let h = make(stand, "Ask, or say what to do", "Field", Kind::Line).unwrap();
            set_font(h, Font { px: 18, ..Default::default() });
            unsafe {
                let _ = SetWindowPos(h, None, 0, 0, wide, high, SWP_NOZORDER | SWP_NOACTIVATE);
                SendMessageW(h, WM_SETFOCUS, WPARAM(0), LPARAM(0));
            }
            let go = |n: usize| ALL.with_borrow_mut(|a| (0..n).for_each(|_| { a.get_mut(&(h.0 as isize)).unwrap().block.tick(0.016); }));
            go(3);
            rows.push(picture(h, wide, high));
            go(60);
            rows.push(picture(h, wide, high));
            for c in "message Anna to say Good night mia".chars() {
                unsafe { SendMessageW(h, WM_CHAR, WPARAM(c as usize), LPARAM(1)) };
                go(5);
                if c == 'g' || c == 'A' {
                    rows.push(picture(h, wide, high));
                }
            }
            go(20);
            rows.push(picture(h, wide, high));
            unsafe { SendMessageW(h, EM_SETSEL, WPARAM(14), LPARAM(14)) };
            for n in [2, 2, 2, 3, 4, 20] {
                go(n);
                rows.push(picture(h, wide, high));
            }
            go(60);
            rows.push(picture(h, wide, high));
            let _ = unsafe { DestroyWindow(h) };
        }
        let _ = unsafe { DestroyWindow(stand) };
        let (w, rh) = (wide as usize, high as usize + 4);
        let mut out = format!("P6 {} {} 255\n", w * k * 2, rh * k * rows.len() / 2).into_bytes();
        for y in 0..rh * k * rows.len() / 2 {
            for x in 0..w * k * 2 {
                let (row, line, col) = (y / k / rh, y / k % rh, x / k);
                let p = rows[row + if col >= w { rows.len() / 2 } else { 0 }].get(line * w + col % w).filter(|_| line < high as usize).copied().unwrap_or([90, 90, 90, 0]);
                out.extend([p[2], p[1], p[0]]);
            }
        }
        std::fs::write(to, out).unwrap();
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
