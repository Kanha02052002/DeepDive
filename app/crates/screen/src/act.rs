//! Using one control without the mouse or keyboard, and putting it back.

use crate::{
    snap::{self, classic_edit, Fnv},
    win,
};
use deepdive_types::{Element, Role, ScreenError, Target, Undo};
use std::{
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};
use windows::{
    core::{Error, Interface, BSTR, HSTRING, VARIANT},
    Win32::{Foundation::*, UI::{Accessibility::*, WindowsAndMessaging::*}},
};

type Res<T> = Result<T, ScreenError>;

const EM_SETSEL: u32 = 0xb1;
const EM_REPLACESEL: u32 = 0xc2;
/// Documents longer than this are not compared, so typing in them cannot be undone.
const LONGEST: i32 = 200_000;

/// Carries a control to the thread that uses it.
pub struct Carry<T>(pub T);
// Objects from the multithreaded apartment may be used from any thread in it.
unsafe impl<T> Send for Carry<T> {}
impl<T> Carry<T> {
    pub fn take(self) -> T {
        self.0
    }
}

pub enum Went<T> {
    Back(T),
    /// The app opened a dialog and will not answer until it is closed.
    Dialog,
}

/// Runs `f` on another thread, so an app that does not come back cannot freeze the caller.
/// The thread ends by itself when UI Automation gives up on the app.
pub fn guarded<T: Send + 'static>(top: HWND, ms: u64, f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<Went<T>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || tx.send(f()))
        .map_err(|e| ScreenError::Failed(e.to_string()))?;
    let start = Instant::now();
    let open = win::enabled(top);
    loop {
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(r) => return r.map(Went::Back),
            Err(RecvTimeoutError::Disconnected) => return Err(ScreenError::Unknown("the action stopped halfway".into())),
            Err(RecvTimeoutError::Timeout) if open && win::exists(top) && !win::enabled(top) => return Ok(Went::Dialog),
            Err(RecvTimeoutError::Timeout) if start.elapsed().as_millis() as u64 > ms => {
                return Err(ScreenError::Unknown("the app did not answer in time".into()))
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// An error from a call that changes something. Only the errors that come before anything happens are "not done".
fn sent(e: Error) -> ScreenError {
    match e.code().0 as u32 {
        UIA_E_ELEMENTNOTENABLED => ScreenError::Failed("this control is switched off".into()),
        UIA_E_NOTSUPPORTED | UIA_E_INVALIDOPERATION => ScreenError::Failed("this control does not allow that right now".into()),
        c => ScreenError::Unknown(format!("the app reported {c:#010x}")),
    }
}

fn unread(_: Error) -> ScreenError {
    ScreenError::Stale
}

/// Looks for up to a quarter of a second for the effect of an action; some apps apply it a moment later.
fn soon(mut ok: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + Duration::from_millis(250);
    loop {
        if ok() {
            return true;
        }
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

fn pattern<T: Interface>(el: &IUIAutomationElement, id: UIA_PATTERN_ID) -> Res<T> {
    unsafe { el.GetCurrentPatternAs(id) }.map_err(unread)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    Toggle,
    Select,
    Invoke,
    Expand,
}

/// Which of a control's abilities to use. `open` is a press; otherwise it is a plain click, which only picks a list item.
pub fn step(e: &Element, open: bool) -> Option<Step> {
    let picks = matches!(e.role, Role::Radio | Role::Tab) || (!open && matches!(e.role, Role::ListItem | Role::TreeItem));
    if e.can.toggle {
        Some(Step::Toggle)
    } else if e.can.select && picks {
        Some(Step::Select)
    } else if e.can.press {
        Some(Step::Invoke)
    } else if e.can.select {
        Some(Step::Select)
    } else if e.can.expand {
        Some(Step::Expand)
    } else {
        None
    }
}

pub fn press(auto: &IUIAutomation, el: &IUIAutomationElement, target: Target, how: Step) -> Res<Option<Undo>> {
    match how {
        Step::Toggle => toggle(el, target),
        Step::Select => select(auto, el, target),
        Step::Invoke => {
            let p: IUIAutomationInvokePattern = pattern(el, UIA_InvokePatternId)?;
            unsafe { p.Invoke() }.map_err(sent)?;
            Ok(None)
        }
        Step::Expand => {
            let p: IUIAutomationExpandCollapsePattern = pattern(el, UIA_ExpandCollapsePatternId)?;
            let open = unsafe { p.CurrentExpandCollapseState() }.map_err(unread)? == ExpandCollapseState_Expanded;
            unsafe { if open { p.Collapse() } else { p.Expand() } }.map_err(sent)?;
            Ok(None)
        }
    }
}

fn toggle(el: &IUIAutomationElement, target: Target) -> Res<Option<Undo>> {
    let p: IUIAutomationTogglePattern = pattern(el, UIA_TogglePatternId)?;
    let state = || unsafe { p.CurrentToggleState() };
    let was = state().map_err(unread)?;
    unsafe { p.Toggle() }.map_err(sent)?;
    if !soon(|| state().is_ok_and(|s| s != was)) {
        return Err(ScreenError::Unknown("the switch did not change".into()));
    }
    let clear = was != ToggleState_Indeterminate && state().is_ok_and(|s| s != ToggleState_Indeterminate);
    Ok(clear.then_some(Undo::Toggle { target, was_on: was == ToggleState_On }))
}

pub fn undo_toggle(el: &IUIAutomationElement, was_on: bool) -> Res<()> {
    let p: IUIAutomationTogglePattern = pattern(el, UIA_TogglePatternId)?;
    let is = |on: bool| unsafe { p.CurrentToggleState() }.is_ok_and(|s| s == if on { ToggleState_On } else { ToggleState_Off });
    if !is(!was_on) {
        return Err(changed());
    }
    unsafe { p.Toggle() }.map_err(sent)?;
    if soon(|| is(was_on)) { Ok(()) } else { Err(ScreenError::Unknown("the switch did not change back".into())) }
}

fn changed() -> ScreenError {
    ScreenError::Failed("it has been changed since, so it was left alone".into())
}

pub fn name_of(el: &IUIAutomationElement) -> String {
    snap::label(&unsafe { el.CurrentName() }.unwrap_or_default().to_string())
}

fn is_selected(el: &IUIAutomationElement) -> bool {
    pattern::<IUIAutomationSelectionItemPattern>(el, UIA_SelectionItemPatternId).is_ok_and(|p| unsafe { p.CurrentIsSelected() }.is_ok_and(|b| b.as_bool()))
}

/// What holds the choices that go together: the list, or whatever surrounds a set of radio buttons.
struct Group {
    around: IUIAutomationElement,
    kind: UIA_CONTROLTYPE_ID,
    list: Option<IUIAutomationSelectionPattern>,
}

impl Group {
    fn of(auto: &IUIAutomation, el: &IUIAutomationElement) -> Res<Self> {
        unsafe {
            let p: IUIAutomationSelectionItemPattern = pattern(el, UIA_SelectionItemPatternId)?;
            let kind = el.CurrentControlType().map_err(unread)?;
            if let Ok(c) = p.CurrentSelectionContainer() {
                let list = c.GetCurrentPatternAs(UIA_SelectionPatternId).ok();
                return Ok(Self { around: c, kind, list });
            }
            let around = auto.ControlViewWalker().and_then(|w| w.GetParentElement(el)).map_err(unread)?;
            Ok(Self { around, kind, list: None })
        }
    }

    fn members(&self, auto: &IUIAutomation, only: Option<(UIA_PROPERTY_ID, VARIANT)>) -> Vec<IUIAutomationElement> {
        unsafe {
            let find = || {
                let mut c = auto.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(self.kind.0))?;
                if let Some((p, v)) = only {
                    c = auto.CreateAndCondition(&c, &auto.CreatePropertyCondition(p, &v)?)?;
                }
                self.around.FindAll(TreeScope_Descendants, &c)
            };
            find().map(all).unwrap_or_default()
        }
    }

    fn chosen(&self, auto: &IUIAutomation) -> Vec<String> {
        let list = self.list.as_ref().and_then(|l| unsafe { l.GetCurrentSelection() }.ok()).map(all);
        let on = list.unwrap_or_else(|| self.members(auto, Some((UIA_SelectionItemIsSelectedPropertyId, VARIANT::from(true)))));
        on.iter().map(name_of).collect()
    }

    fn may_be_empty(&self) -> bool {
        self.list.as_ref().is_some_and(|l| unsafe { l.CurrentIsSelectionRequired() }.is_ok_and(|b| !b.as_bool()))
    }
}

fn all(a: IUIAutomationElementArray) -> Vec<IUIAutomationElement> {
    (0..unsafe { a.Length() }.unwrap_or(0)).filter_map(|i| unsafe { a.GetElement(i) }.ok()).collect()
}

fn select(auto: &IUIAutomation, el: &IUIAutomationElement, target: Target) -> Res<Option<Undo>> {
    let p: IUIAutomationSelectionItemPattern = pattern(el, UIA_SelectionItemPatternId)?;
    if is_selected(el) {
        return Ok(None);
    }
    let group = Group::of(auto, el).ok();
    let was = group.as_ref().map(|g| g.chosen(auto));
    unsafe { p.Select() }.map_err(sent)?;
    if !soon(|| is_selected(el)) {
        return Err(ScreenError::Unknown("it did not become selected".into()));
    }
    let (Some(g), Some(mut was)) = (group, was) else { return Ok(None) };
    // Several radio groups can share one parent; the one that lost its mark is the one to restore.
    let still = g.chosen(auto);
    was.retain(|n| !still.contains(n));
    let before = match &mut was[..] {
        [one] if !one.is_empty() => std::mem::take(one),
        [] if g.may_be_empty() && still.len() == 1 => String::new(),
        _ => return Ok(None),
    };
    Ok(Some(Undo::Select { target, before }))
}

pub fn undo_select(auto: &IUIAutomation, el: &IUIAutomationElement, before: &str) -> Res<()> {
    if !is_selected(el) {
        return Err(changed());
    }
    let p: IUIAutomationSelectionItemPattern = pattern(el, UIA_SelectionItemPatternId)?;
    if before.is_empty() {
        unsafe { p.RemoveFromSelection() }.map_err(sent)?;
        return if soon(|| !is_selected(el)) { Ok(()) } else { Err(ScreenError::Unknown("it stayed selected".into())) };
    }
    let mut same = Group::of(auto, el)?.members(auto, None);
    same.retain(|m| name_of(m) == before);
    let [old] = &same[..] else { return Err(ScreenError::Failed("what was selected before cannot be found".into())) };
    let p: IUIAutomationSelectionItemPattern = pattern(old, UIA_SelectionItemPatternId)?;
    unsafe { p.Select() }.map_err(sent)?;
    if soon(|| is_selected(old)) { Ok(()) } else { Err(ScreenError::Unknown("the old choice did not come back".into())) }
}

/// How a field takes text without the keyboard.
pub enum Field {
    /// A classic edit window. Messages behave like typing: the app hears about it and keeps its own undo.
    Classic(HWND),
    Value(IUIAutomationValuePattern),
}

impl Field {
    pub fn of(el: &IUIAutomationElement) -> Res<Option<Self>> {
        unsafe {
            let native = el.CurrentNativeWindowHandle().unwrap_or_default();
            if !native.is_invalid() && classic_edit(&win::class(native)) {
                return Self::classic(native).map(Some);
            }
            let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) else { return Ok(None) };
            if p.CurrentIsReadOnly().is_ok_and(|r| r.as_bool()) {
                return Err(ScreenError::Failed("this field is read-only".into()));
            }
            Ok(Some(Self::Value(p)))
        }
    }

    pub fn classic(h: HWND) -> Res<Self> {
        let style = unsafe { GetWindowLongW(h, GWL_STYLE) };
        if style & ES_PASSWORD != 0 {
            return Err(password());
        }
        if style & ES_READONLY != 0 {
            return Err(ScreenError::Failed("this field is read-only".into()));
        }
        Ok(Self::Classic(h))
    }

    fn read(&self) -> Res<String> {
        match self {
            Self::Value(p) => unsafe { p.CurrentValue() }.map(|v| v.to_string()).map_err(unread),
            Self::Classic(h) => {
                let n = message(*h, WM_GETTEXTLENGTH, 0, 0)?;
                let mut b = vec![0u16; n + 2];
                let got = message(*h, WM_GETTEXT, b.len(), b.as_mut_ptr() as isize)?;
                Ok(String::from_utf16_lossy(&b[..got.min(b.len())]))
            }
        }
    }

    /// Returns what the field held before and what it holds now. `at_caret` puts the text where the caret is.
    pub fn write(&self, text: &str, append: bool, at_caret: bool) -> Res<(String, String)> {
        let before = self.read()?;
        match self {
            Self::Value(p) => {
                let want = if append { format!("{before}{text}") } else { text.to_string() };
                unsafe { p.SetValue(&BSTR::from(want.as_str())) }.map_err(sent)?;
                if want != before && !soon(|| self.read().is_ok_and(|v| v != before)) {
                    return Err(ScreenError::Unknown("the field still holds its old text".into()));
                }
            }
            Self::Classic(h) => {
                let many = unsafe { GetWindowLongW(*h, GWL_STYLE) } & ES_MULTILINE != 0;
                let text = text.replace("\r\n", "\n").replace('\n', if many { "\r\n" } else { " " });
                match (append, at_caret) {
                    (true, true) => {}
                    (true, false) => drop(message(*h, EM_SETSEL, i32::MAX as usize, i32::MAX as isize)?),
                    (false, _) => drop(message(*h, EM_SETSEL, 0, -1)?),
                }
                replace(*h, &text)?;
                if !text.is_empty() && self.read()? == before && (append || text != before) {
                    return Err(ScreenError::Failed("the field did not take the text".into()));
                }
            }
        }
        let after = self.read().map_err(|_| ScreenError::Unknown("the field could not be read afterwards".into()))?;
        Ok((before, after))
    }

    pub fn restore(&self, before: &str, after: &str) -> Res<()> {
        if self.read()? != after {
            return Err(changed());
        }
        match self {
            Self::Value(p) => unsafe { p.SetValue(&BSTR::from(before)) }.map_err(sent)?,
            Self::Classic(h) => {
                // Only the part that differs is touched, so formatting around it survives.
                let rich = win::class(*h).to_lowercase().contains("richedit");
                let units = |s: &str| -> Vec<u16> { if rich { s.replace("\r\n", "\r") } else { s.to_string() }.encode_utf16().collect() };
                let (old, new) = (units(before), units(after));
                let (start, tail) = difference(&old, &new);
                message(*h, EM_SETSEL, start, (new.len() - tail) as isize)?;
                replace(*h, &String::from_utf16_lossy(&old[start..old.len() - tail]))?;
            }
        }
        if soon(|| self.read().is_ok_and(|v| v == before)) { Ok(()) } else { Err(ScreenError::Unknown("the old text did not come back exactly".into())) }
    }
}

/// How many units are the same at the start and at the end, never splitting a character or a line break.
fn difference(a: &[u16], b: &[u16]) -> (usize, usize) {
    let most = a.len().min(b.len());
    let mut start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let joined = |u: u16| u == 13 || (0xd800..0xdc00).contains(&u);
    while start > 0 && joined(a[start - 1]) {
        start -= 1;
    }
    let mut tail = a.iter().rev().zip(b.iter().rev()).take(most - start).take_while(|(x, y)| x == y).count();
    while tail > 0 && (a[a.len() - tail] == 10 || (0xdc00..0xe000).contains(&a[a.len() - tail])) {
        tail -= 1;
    }
    (start, tail)
}

fn message(h: HWND, m: u32, w: usize, l: isize) -> Res<usize> {
    let mut out = 0usize;
    let ok = unsafe { SendMessageTimeoutW(h, m, WPARAM(w), LPARAM(l), SMTO_ABORTIFHUNG, 2000, Some(&mut out)) }.0 != 0;
    if ok { Ok(out) } else { Err(ScreenError::Stale) }
}

fn replace(h: HWND, text: &str) -> Res<()> {
    let t = HSTRING::from(text);
    message(h, EM_REPLACESEL, 1, t.as_ptr() as isize).map(drop).map_err(|_| ScreenError::Unknown("the field did not answer".into()))
}

pub fn password() -> ScreenError {
    ScreenError::Refused("DeepDive never types into password fields".into())
}

/// The text of a field or document as a hash, to tell later whether anyone changed it. The text is dropped at once.
pub fn text_mark(el: &IUIAutomationElement) -> Option<u64> {
    unsafe {
        let text = match el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
            Ok(t) => t.DocumentRange().and_then(|r| r.GetText(LONGEST)).ok()?,
            Err(_) => el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).and_then(|v| v.CurrentValue()).ok()?,
        };
        if text.len() >= LONGEST as usize {
            return None;
        }
        let mut h = Fnv::new();
        h.add(text.to_string().as_bytes());
        Some(h.0)
    }
}

/// What a field holds, or what a label says. Never called for a protected field.
pub fn read(el: &IUIAutomationElement, role: Role) -> Res<String> {
    unsafe {
        let value = || el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).and_then(|v| v.CurrentValue()).map(|v| v.to_string());
        match role {
            Role::Field | Role::Document => {
                let native = el.CurrentNativeWindowHandle().unwrap_or_default();
                if !native.is_invalid() && classic_edit(&win::class(native)) {
                    // The last check, on the window itself: Windows must never be asked for a password.
                    return if GetWindowLongW(native, GWL_STYLE) & ES_PASSWORD != 0 { Err(password()) } else { Field::Classic(native).read() };
                }
                let text = || el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).and_then(|t| t.DocumentRange()?.GetText(LONGEST)).map(|t| t.to_string());
                value().or_else(|_| text()).map_err(|_| ScreenError::Failed("this field does not say what it holds".into()))
            }
            Role::Dropdown => value().or_else(|_| el.CurrentName().map(|n| n.to_string())).map_err(unread),
            Role::Slider => {
                let range = pattern::<IUIAutomationRangeValuePattern>(el, UIA_RangeValuePatternId).and_then(|p| p.CurrentValue().map_err(unread));
                range.map(|v| v.to_string()).or_else(|_| value().map_err(unread))
            }
            _ => el.CurrentName().map(|n| n.to_string()).map_err(unread),
        }
    }
}

/// Three lines per notch, like a mouse wheel. Goes to the end at most.
pub fn scroll(el: &IUIAutomationElement, notches: i32) -> Res<()> {
    let p: IUIAutomationScrollPattern = pattern(el, UIA_ScrollPatternId)?;
    let by = if notches > 0 { ScrollAmount_SmallIncrement } else { ScrollAmount_SmallDecrement };
    let at = || unsafe { p.CurrentVerticalScrollPercent() }.unwrap_or(-1.0);
    let end = if notches > 0 { 100.0 } else { 0.0 };
    for i in 0..notches.unsigned_abs().min(50) * 3 {
        if at() == end {
            break;
        }
        match unsafe { p.Scroll(ScrollAmount_NoAmount, by) } {
            Err(_) if i > 0 => break,
            r => r.map_err(sent)?,
        }
    }
    Ok(())
}

/// The nearest thing around a control that scrolls, starting with itself.
pub fn scroller(auto: &IUIAutomation, el: &IUIAutomationElement) -> Option<IUIAutomationElement> {
    let walker = unsafe { auto.ControlViewWalker() }.ok()?;
    let mut el = el.clone();
    for _ in 0..12 {
        if scrolls(&el) {
            return Some(el);
        }
        el = unsafe { walker.GetParentElement(&el) }.ok()?;
    }
    None
}

fn scrolls(el: &IUIAutomationElement) -> bool {
    pattern::<IUIAutomationScrollPattern>(el, UIA_ScrollPatternId).is_ok_and(|p| unsafe { p.CurrentVerticallyScrollable() }.is_ok_and(|b| b.as_bool()))
}

pub fn same_name(want: &str, role: Role, now: &str) -> bool {
    // A field whose name was only its contents was given an empty name.
    want == now || (want.is_empty() && matches!(role, Role::Field | Role::Document | Role::Dropdown))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(role: Role, f: impl Fn(&mut deepdive_types::Can)) -> Element {
        let mut e = Element { role, ..snap::blank() };
        f(&mut e.can);
        e
    }

    #[test]
    fn the_right_ability_is_used() {
        assert_eq!(step(&el(Role::Checkbox, |c| (c.toggle, c.press) = (true, true)), true), Some(Step::Toggle));
        assert_eq!(step(&el(Role::Radio, |c| (c.select, c.press) = (true, true)), true), Some(Step::Select));
        let item = el(Role::ListItem, |c| (c.select, c.press) = (true, true));
        assert_eq!((step(&item, true), step(&item, false)), (Some(Step::Invoke), Some(Step::Select)));
        assert_eq!(step(&el(Role::Dropdown, |c| c.expand = true), true), Some(Step::Expand));
        assert_eq!(step(&el(Role::Text, |_| ()), true), None);
    }

    #[test]
    fn only_the_difference_is_put_back() {
        let d = |a: &str, b: &str| difference(&a.encode_utf16().collect::<Vec<_>>(), &b.encode_utf16().collect::<Vec<_>>());
        assert_eq!(d("hello", "hello world"), (5, 0));
        assert_eq!(d("aXc", "aYYc"), (1, 1));
        assert_eq!(d("", "new"), (0, 0));
        assert_eq!(d("aa", "aaa"), (2, 0));
        assert_eq!(d("one\r\ntwo", "one\rX\ntwo"), (3, 3));
        assert_eq!(d("😀", "😁"), (0, 0));
    }

    #[test]
    fn errors_after_sending_are_unknown() {
        let e = |c: u32| sent(Error::from_hresult(windows::core::HRESULT(c as i32)));
        assert!(matches!(e(UIA_E_ELEMENTNOTENABLED), ScreenError::Failed(_)));
        assert!(matches!(e(UIA_E_TIMEOUT), ScreenError::Unknown(_)));
        assert!(matches!(e(UIA_E_ELEMENTNOTAVAILABLE), ScreenError::Unknown(_)));
    }
}
