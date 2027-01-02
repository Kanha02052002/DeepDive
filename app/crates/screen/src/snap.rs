//! Reads a window through UI Automation: one cross-process call per top-level window.

use crate::win;
use std::time::{Duration, Instant};
use deepdive_types::{Can, Element, Rect, Role, ScreenError, WindowId};
use windows::{
    core::{Interface, Result, BSTR, VARIANT},
    Win32::{
        Foundation::{E_FAIL, HWND, POINT, RECT},
        System::Com::*,
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
};

/// More controls than this are not worth offering to a small model, and cost memory.
const MOST: usize = 400;
const MOST_TEXT: usize = 150;
/// A web page is mostly text, and what it says is what people ask about.
const WEB_TEXT: usize = 300;
const DEEPEST: u32 = 60;
const NAME: usize = 160;
/// A paragraph of a web page.
const PARAGRAPH: usize = 500;

pub struct Uia {
    pub auto: IUIAutomation,
    /// Only for tests: every window is read part by part.
    pub parts: bool,
    seen: IUIAutomationCacheRequest,
    all: IUIAutomationCacheRequest,
    light: IUIAutomationCacheRequest,
    one: IUIAutomationCacheRequest,
    /// What the three requests above keep, for reading a window part by part.
    control: IUIAutomationCondition,
    shown: IUIAutomationCondition,
}

/// How long a window may take that has to be read part by part.
const PARTS: Duration = Duration::from_millis(2500);

/// A control as it was read, with what is needed to use it.
#[derive(Clone)]
pub struct Live {
    pub el: IUIAutomationElement,
    pub top: HWND,
    pub web: bool,
    pub dialog: bool,
}

pub struct Bar {
    pub key: u64,
    /// `None` for a bar that only shows that something is going on.
    pub value: Option<f64>,
}

#[derive(Default)]
pub struct Scan {
    pub elements: Vec<Element>,
    pub live: Vec<Live>,
    pub fingerprint: u64,
    /// Like the fingerprint, but a running clock does not change it.
    pub settle: u64,
    pub bars: Vec<Bar>,
    pub loading: bool,
    pub running: bool,
    /// A web page is there but its contents have not arrived.
    pub hollow: bool,
    /// Parts that gave no answer when the window had to be read part by part.
    pub left_out: usize,
    texts: usize,
}

const PROPERTIES: [UIA_PROPERTY_ID; 26] = [
    UIA_NamePropertyId, UIA_ControlTypePropertyId, UIA_BoundingRectanglePropertyId, UIA_IsEnabledPropertyId,
    UIA_IsPasswordPropertyId, UIA_AutomationIdPropertyId, UIA_HelpTextPropertyId, UIA_HasKeyboardFocusPropertyId,
    UIA_NativeWindowHandlePropertyId, UIA_FrameworkIdPropertyId, UIA_IsDialogPropertyId, UIA_ClassNamePropertyId,
    UIA_IsInvokePatternAvailablePropertyId, UIA_IsTogglePatternAvailablePropertyId, UIA_IsSelectionItemPatternAvailablePropertyId,
    UIA_IsExpandCollapsePatternAvailablePropertyId, UIA_IsValuePatternAvailablePropertyId, UIA_IsTextPatternAvailablePropertyId,
    UIA_ToggleToggleStatePropertyId, UIA_SelectionItemIsSelectedPropertyId, UIA_ValueIsReadOnlyPropertyId,
    UIA_ScrollVerticallyScrollablePropertyId, UIA_RangeValueValuePropertyId, UIA_RangeValueMaximumPropertyId,
    UIA_WindowWindowInteractionStatePropertyId, UIA_LegacyIAccessibleStatePropertyId,
];

/// Enough to tell whether anything a person can see is still changing.
const LIGHT: [UIA_PROPERTY_ID; 12] = [
    UIA_NamePropertyId, UIA_ControlTypePropertyId, UIA_BoundingRectanglePropertyId, UIA_IsEnabledPropertyId,
    UIA_AutomationIdPropertyId, UIA_NativeWindowHandlePropertyId, UIA_FrameworkIdPropertyId, UIA_ToggleToggleStatePropertyId,
    UIA_SelectionItemIsSelectedPropertyId, UIA_RangeValueValuePropertyId, UIA_RangeValueMaximumPropertyId,
    UIA_WindowWindowInteractionStatePropertyId,
];

impl Uia {
    pub fn new() -> Result<Self> {
        unsafe {
            let auto: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            let two: IUIAutomation2 = auto.cast()?;
            two.SetConnectionTimeout(1000)?;
            two.SetTransactionTimeout(3000)?;
            // Otherwise using a pattern moves the keyboard focus, away from where the person is typing.
            two.SetAutoSetFocus(false)?;
            let make = |properties: &[UIA_PROPERTY_ID], scope, filter: Option<&IUIAutomationCondition>, mode| -> Result<IUIAutomationCacheRequest> {
                let r = auto.CreateCacheRequest()?;
                for p in properties {
                    r.AddProperty(*p)?;
                }
                r.SetTreeScope(scope)?;
                r.SetAutomationElementMode(mode)?;
                if let Some(f) = filter {
                    r.SetTreeFilter(f)?;
                }
                Ok(r)
            };
            let control = auto.ControlViewCondition()?;
            let shown = auto.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false))?;
            let shown = auto.CreateAndCondition(&control, &shown)?;
            Ok(Self {
                seen: make(&PROPERTIES, TreeScope_Subtree, Some(&shown), AutomationElementMode_Full)?,
                all: make(&PROPERTIES, TreeScope_Subtree, Some(&control), AutomationElementMode_Full)?,
                light: make(&LIGHT, TreeScope_Subtree, Some(&shown), AutomationElementMode_None)?,
                one: make(&PROPERTIES, TreeScope_Element, None, AutomationElementMode_Full)?,
                control,
                shown,
                parts: false,
                auto,
            })
        }
    }

    /// Everything a person could use in the window and its dialogs, dialogs first because they cover it.
    /// `hidden` also returns controls that are scrolled out of view.
    pub fn scan(&self, window: WindowId, hidden: bool) -> std::result::Result<Scan, ScreenError> {
        self.walk_all(window, true, hidden)
    }

    /// A quicker look, only for comparing `settle` and seeing whether the app is busy.
    pub fn look(&self, window: WindowId) -> std::result::Result<Scan, ScreenError> {
        self.walk_all(window, false, false)
    }

    fn walk_all(&self, window: WindowId, keep: bool, hidden: bool) -> std::result::Result<Scan, ScreenError> {
        let main = win::hwnd(window);
        if !win::exists(main) {
            return Err(ScreenError::Closed);
        }
        let pid = win::pid(main);
        let mut roots: Vec<(HWND, bool)> = win::tops()
            .into_iter()
            .filter(|t| t.h != main && !t.class.starts_with("tooltips_") && (win::belongs(t.h, main) || (t.pid == pid && t.class == "#32768")))
            .map(|t| (t.h, t.class == "#32770" || t.style & WS_CAPTION.0 == WS_CAPTION.0))
            .collect();
        let owned = unsafe { GetWindow(main, GW_OWNER) }.is_ok_and(|o| !o.is_invalid());
        roots.push((main, owned || win::class(main) == "#32770"));

        let mut out = Scan::default();
        let mut origin = RECT::default();
        let _ = unsafe { GetWindowRect(main, &mut origin) };
        for (top, dialog) in roots {
            if !win::answers(top, 1000) {
                if top != main {
                    continue;
                }
                return Err(ScreenError::Failed("the app is not responding".into()));
            }
            let small = win::minimised(top);
            let request = if !keep { &self.light } else if hidden || small { &self.all } else { &self.seen };
            let place = Place { top, web: false, dialog, usable: win::enabled(top), any_size: small || hidden, keep };
            let whole = if self.parts { Err(E_FAIL.into()) } else { unsafe { self.auto.ElementFromHandleBuildCache(top, request) } };
            let root = match whole {
                Ok(r) => r,
                // One part that gives no answer spoils the whole question.
                Err(e) if win::exists(top) && e.code().0 as u32 != UIA_E_TIMEOUT && self.in_parts(request, hidden || small, place, &mut out) => {
                    deepdive_types::trace::log("look", format!("{} gave no answer as a whole ({:#010x}), so it was read in parts: {} controls, {} parts left out", win::describe(top).app, e.code().0, out.elements.len(), out.left_out));
                    continue;
                }
                Err(_) if top != main => continue,
                Err(_) if !win::exists(main) => return Err(ScreenError::Closed),
                Err(e) => return Err(ScreenError::Failed(format!("the window could not be read ({:#010x})", e.code().0))),
            };
            if top == main {
                out.running = number(&root, UIA_WindowWindowInteractionStatePropertyId) == Some(WindowInteractionState_Running.0);
            }
            self.walk(&root, place, 0, &mut out);
        }
        let mut full = Fnv::new();
        let mut settle = Fnv::new();
        for e in &out.elements {
            // A quick look cannot tell what other kinds of control can do, so they do not count for settling.
            let counts = e.role != Role::Other;
            let r = [e.rect.x - origin.left, e.rect.y - origin.top, e.rect.w, e.rect.h];
            let state = [e.role as u8, e.enabled as u8, e.on.map_or(2, u8::from)];
            for h in [Some(&mut full), counts.then_some(&mut settle)].into_iter().flatten() {
                h.add(&state);
                r.iter().for_each(|n| h.add(&n.to_le_bytes()));
            }
            full.add(e.name.as_bytes());
            full.add(&[e.password as u8]);
            if counts {
                settle.words(if e.name == e.help { "" } else { &e.name });
            }
        }
        out.fingerprint = full.0;
        out.settle = settle.0;
        Ok(out)
    }

    /// A window that does not answer for all of itself at once: each part is asked on its own, and those that fail are asked for
    /// what is in them. False when nothing came of it.
    fn in_parts(&self, request: &IUIAutomationCacheRequest, all: bool, place: Place, out: &mut Scan) -> bool {
        let until = Instant::now() + PARTS;
        let wanted = if all { &self.control } else { &self.shown };
        let had = out.elements.len();
        let ask = |h: HWND| unsafe { self.auto.ElementFromHandleBuildCache(h, &self.one).or_else(|_| self.auto.ElementFromHandle(h)) };
        if let Ok(root) = ask(place.top) {
            self.part(&root, request, wanted, place, 0, until, out);
        }
        if out.elements.len() > had {
            return true;
        }
        // The frame says nothing, but what is in it may be windows of their own.
        let mut read: Vec<HWND> = vec![];
        for h in win::inside(place.top) {
            if Instant::now() > until {
                break;
            }
            if read.iter().any(|r| unsafe { IsChild(*r, h) }.as_bool()) {
                continue;
            }
            let before = out.elements.len();
            match unsafe { self.auto.ElementFromHandleBuildCache(h, request) } {
                Ok(e) => self.visit(&e, place, 0, out),
                Err(_) => {
                    if let Ok(e) = ask(h) {
                        self.part(&e, request, wanted, place, 0, until, out);
                    }
                }
            }
            if out.elements.len() > before {
                read.push(h);
            }
        }
        out.elements.len() > had
    }

    /// What is in `el`, one child after the other.
    #[allow(clippy::too_many_arguments)]
    fn part(&self, el: &IUIAutomationElement, request: &IUIAutomationCacheRequest, wanted: &IUIAutomationCondition, place: Place, depth: u32, until: Instant, out: &mut Scan) {
        for c in self.children(el, wanted, until) {
            if Instant::now() > until || out.elements.len() >= MOST + WEB_TEXT {
                out.left_out += 1;
                return;
            }
            match unsafe { c.BuildUpdatedCache(request) } {
                Ok(full) => self.visit(&full, place, depth, out),
                Err(_) if depth < DEEPEST => {
                    out.left_out += 1;
                    let inner = self.take(&c, place, out);
                    self.part(&c, request, wanted, inner, depth + 1, until, out);
                }
                Err(_) => out.left_out += 1,
            }
        }
    }

    fn children(&self, el: &IUIAutomationElement, wanted: &IUIAutomationCondition, until: Instant) -> Vec<IUIAutomationElement> {
        unsafe {
            if let Ok(all) = el.FindAllBuildCache(TreeScope_Children, wanted, &self.one) {
                return (0..all.Length().unwrap_or(0)).filter_map(|i| all.GetElement(i).ok()).collect();
            }
            // From one to the next, up to the one that fails.
            let Ok(walker) = self.auto.CreateTreeWalker(wanted) else { return vec![] };
            let (mut found, mut next) = (vec![], walker.GetFirstChildElementBuildCache(el, &self.one));
            while let Ok(c) = next {
                if found.len() >= MOST || Instant::now() > until {
                    break;
                }
                next = walker.GetNextSiblingElementBuildCache(&c, &self.one);
                found.push(c);
            }
            found
        }
    }

    fn walk(&self, el: &IUIAutomationElement, place: Place, depth: u32, out: &mut Scan) {
        let Ok(children) = (unsafe { el.GetCachedChildren() }) else { return };
        for i in 0..unsafe { children.Length() }.unwrap_or(0) {
            let Ok(c) = (unsafe { children.GetElement(i) }) else { continue };
            self.visit(&c, place, depth, out);
        }
    }

    /// One control with all that is in it, as it was read.
    fn visit(&self, c: &IUIAutomationElement, place: Place, depth: u32, out: &mut Scan) {
        // The arrows of a scroll bar are not worth a choice; scrolling has its own action.
        if unsafe { c.CachedControlType() }.unwrap_or_default() == UIA_ScrollBarControlTypeId {
            return;
        }
        let inner = self.take(c, place, out);
        if inner.web && !place.web && unsafe { c.GetCachedChildren() }.and_then(|k| unsafe { k.Length() }).unwrap_or(0) == 0 {
            out.hollow = true;
        }
        if depth < DEEPEST && out.elements.len() < MOST + WEB_TEXT {
            self.walk(c, inner, depth + 1, out);
        }
    }

    /// The control alone, and what is true for everything in it.
    fn take(&self, c: &IUIAutomationElement, place: Place, out: &mut Scan) -> Place {
        let kind = unsafe { c.CachedControlType() }.unwrap_or_default();
        let mut inner = place;
        inner.dialog |= yes(c, UIA_IsDialogPropertyId) == Some(true);
        if kind == UIA_ProgressBarControlTypeId {
            out.bars.extend(bar(c));
        }
        inner.web |= kind == UIA_DocumentControlTypeId && is_web(c);
        if let Some(mut e) = if place.keep { read(c, &inner) } else { glance(c, &inner) } {
            let text = e.role == Role::Text;
            if text {
                out.loading |= says_loading(&e.name);
            }
            let room = if text { out.texts < if inner.web { WEB_TEXT } else { MOST_TEXT } } else { out.elements.len() - out.texts < MOST };
            if room {
                out.texts += text as usize;
                e.id = out.elements.len() as u32;
                out.elements.push(e);
                if place.keep {
                    out.live.push(Live { el: c.clone(), top: place.top, web: inner.web, dialog: inner.dialog });
                }
            }
        }
        inner
    }

    /// The same control as it is right now.
    pub fn again(&self, live: &Live) -> std::result::Result<(Element, IUIAutomationElement), ScreenError> {
        let el = unsafe { live.el.BuildUpdatedCache(&self.one) }.map_err(|_| ScreenError::Stale)?;
        let place = Place { top: live.top, web: live.web, dialog: live.dialog, usable: true, any_size: true, keep: true };
        let e = read(&el, &place).ok_or(ScreenError::Stale)?;
        Ok((e, el))
    }

    /// The control at a place of the screen, when it belongs to this window.
    pub fn under(&self, h: HWND, at: (i32, i32)) -> Option<Element> {
        let there = unsafe { WindowFromPoint(POINT { x: at.0, y: at.1 }) };
        if !win::belongs(unsafe { GetAncestor(there, GA_ROOT) }, h) {
            return None;
        }
        let el = unsafe { self.auto.ElementFromPointBuildCache(POINT { x: at.0, y: at.1 }, &self.one) }.ok()?;
        read(&el, &Place { top: HWND::default(), web: false, dialog: false, usable: true, any_size: true, keep: false })
    }

    pub fn focused(&self) -> Option<(Element, IUIAutomationElement)> {
        let el = unsafe { self.auto.GetFocusedElementBuildCache(&self.one) }.ok()?;
        let place = Place { top: HWND::default(), web: false, dialog: false, usable: true, any_size: true, keep: true };
        // A focused control of an unknown kind still has to be judged, so it is never skipped.
        let e = read(&el, &place).unwrap_or_else(|| Element { password: protected(&el, true), ..blank() });
        Some((e, el))
    }
}

#[derive(Clone, Copy)]
struct Place {
    top: HWND,
    web: bool,
    dialog: bool,
    usable: bool,
    any_size: bool,
    keep: bool,
}

pub fn blank() -> Element {
    Element {
        id: 0, role: Role::Other, name: String::new(), automation_id: String::new(), help: String::new(), in_dialog: false,
        web: false, rect: Rect::default(), enabled: true, focused: false, password: false, filled: false, on: None, can: Can::default(),
    }
}

pub fn yes(el: &IUIAutomationElement, p: UIA_PROPERTY_ID) -> Option<bool> {
    unsafe { el.GetCachedPropertyValueEx(p, true) }.ok().and_then(|v| bool::try_from(&v).ok())
}

pub fn number(el: &IUIAutomationElement, p: UIA_PROPERTY_ID) -> Option<i32> {
    unsafe { el.GetCachedPropertyValueEx(p, true) }.ok().and_then(|v| i32::try_from(&v).ok())
}

fn real(el: &IUIAutomationElement, p: UIA_PROPERTY_ID) -> Option<f64> {
    unsafe { el.GetCachedPropertyValueEx(p, true) }.ok().and_then(|v| f64::try_from(&v).ok())
}

pub fn string(el: &IUIAutomationElement, p: UIA_PROPERTY_ID) -> String {
    unsafe { el.GetCachedPropertyValue(p) }.ok().and_then(|v| BSTR::try_from(&v).ok()).map(|b| b.to_string()).unwrap_or_default()
}

pub fn role(kind: UIA_CONTROLTYPE_ID) -> Role {
    #[allow(non_upper_case_globals)]
    match kind {
        UIA_ButtonControlTypeId | UIA_SplitButtonControlTypeId => Role::Button,
        UIA_CheckBoxControlTypeId => Role::Checkbox,
        UIA_RadioButtonControlTypeId => Role::Radio,
        UIA_EditControlTypeId => Role::Field,
        UIA_DocumentControlTypeId => Role::Document,
        UIA_ComboBoxControlTypeId => Role::Dropdown,
        UIA_ListItemControlTypeId | UIA_DataItemControlTypeId => Role::ListItem,
        UIA_TreeItemControlTypeId => Role::TreeItem,
        UIA_MenuItemControlTypeId => Role::MenuItem,
        UIA_TabItemControlTypeId => Role::Tab,
        UIA_HyperlinkControlTypeId => Role::Link,
        UIA_SliderControlTypeId => Role::Slider,
        UIA_TextControlTypeId => Role::Text,
        _ => Role::Other,
    }
}

/// A password field, or one that will not say.
pub fn protected(el: &IUIAutomationElement, takes_text: bool) -> bool {
    let said = unsafe { el.GetCachedPropertyValueEx(UIA_IsPasswordPropertyId, true) };
    let flag = said.as_ref().ok().and_then(|v| bool::try_from(v).ok());
    if flag == Some(true) || !takes_text {
        return flag == Some(true);
    }
    let old = number(el, UIA_LegacyIAccessibleStatePropertyId);
    let native = unsafe { el.CachedNativeWindowHandle() }.unwrap_or_default();
    let style = !native.is_invalid() && classic_edit(&win::class(native)) && unsafe { GetWindowLongW(native, GWL_STYLE) } & ES_PASSWORD != 0;
    const PROTECTED: i32 = 0x2000_0000;
    style || old.is_some_and(|s| s & PROTECTED != 0) || said.is_err() || (flag.is_none() && old.is_none())
}

/// Edit and rich edit windows, including the renamed ones of older toolkits.
pub fn classic_edit(class: &str) -> bool {
    let c = class.to_lowercase();
    c == "edit" || c.starts_with("richedit") || c.starts_with("windowsforms10.edit") || c.starts_with("windowsforms10.richedit")
}

fn is_web(el: &IUIAutomationElement) -> bool {
    web_kind(&string(el, UIA_FrameworkIdPropertyId), &string(el, UIA_ClassNamePropertyId))
}

fn web_kind(framework: &str, class: &str) -> bool {
    matches!(framework, "Chrome" | "Gecko" | "InternetExplorer" | "WebKit" | "MicrosoftEdge")
        || matches!(class, "Chrome_RenderWidgetHostHWND" | "Internet Explorer_Server" | "MozillaWindowClass")
}

fn bar(el: &IUIAutomationElement) -> Option<Bar> {
    const PBS_MARQUEE: i32 = 8;
    let native = unsafe { el.CachedNativeWindowHandle() }.unwrap_or_default();
    let endless = !native.is_invalid() && unsafe { GetWindowLongW(native, GWL_STYLE) } & PBS_MARQUEE != 0;
    let value = real(el, UIA_RangeValueValuePropertyId).filter(|_| !endless);
    if value.is_some_and(|v| v >= real(el, UIA_RangeValueMaximumPropertyId).unwrap_or(100.0)) {
        return None;
    }
    let r = unsafe { el.CachedBoundingRectangle() }.unwrap_or_default();
    let mut h = Fnv::new();
    h.add(&[r.right - r.left, r.bottom - r.top, native.0 as i32].map(|n| n as u8));
    h.add(string(el, UIA_AutomationIdPropertyId).as_bytes());
    Some(Bar { key: h.0, value })
}

fn says_loading(name: &str) -> bool {
    let n = name.to_lowercase();
    n == "loading" || n.starts_with("please wait") || (n.starts_with("loading") && (n.ends_with("...") || n.ends_with('…')))
}

fn is_on(el: &IUIAutomationElement) -> Option<bool> {
    #[allow(non_upper_case_globals)]
    match number(el, UIA_ToggleToggleStatePropertyId).map(ToggleState) {
        Some(ToggleState_On) => Some(true),
        Some(ToggleState_Off) => Some(false),
        Some(_) => None,
        None => yes(el, UIA_SelectionItemIsSelectedPropertyId),
    }
}

/// The part of a control that counts for settling.
fn glance(el: &IUIAutomationElement, place: &Place) -> Option<Element> {
    unsafe {
        let role = role(el.CachedControlType().ok()?);
        let r = el.CachedBoundingRectangle().unwrap_or_default();
        let rect = Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top };
        let name = named(&el.CachedName().unwrap_or_default().to_string(), role, place);
        if role == Role::Other || (role == Role::Text && name.is_empty()) || (!place.any_size && (rect.w < 2 || rect.h < 2)) {
            return None;
        }
        let enabled = place.usable && el.CachedIsEnabled().is_ok_and(|b| b.as_bool());
        Some(Element { role, name, rect, enabled, on: is_on(el), automation_id: string(el, UIA_AutomationIdPropertyId), ..blank() })
    }
}

fn read(el: &IUIAutomationElement, place: &Place) -> Option<Element> {
    unsafe {
        let role = role(el.CachedControlType().ok()?);
        let r = el.CachedBoundingRectangle().unwrap_or_default();
        let rect = Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top };
        if !place.any_size && (rect.w < 2 || rect.h < 2) {
            return None;
        }
        let is = |p| yes(el, p) == Some(true);
        let writable = is(UIA_IsValuePatternAvailablePropertyId) && yes(el, UIA_ValueIsReadOnlyPropertyId) != Some(true);
        let mut can = Can {
            press: is(UIA_IsInvokePatternAvailablePropertyId),
            toggle: is(UIA_IsTogglePatternAvailablePropertyId),
            select: is(UIA_IsSelectionItemPatternAvailablePropertyId),
            expand: is(UIA_IsExpandCollapsePatternAvailablePropertyId),
            set_text: writable && matches!(role, Role::Field | Role::Document | Role::Dropdown),
            scroll: is(UIA_ScrollVerticallyScrollablePropertyId),
        };
        let help = clean(&string(el, UIA_HelpTextPropertyId));
        let mut name = named(&el.CachedName().unwrap_or_default().to_string(), role, place);
        if name.is_empty() {
            name = help.clone();
        }
        let useful = match role {
            Role::Text => !name.is_empty(),
            Role::Other => can.scroll || (!name.is_empty() && (can.press || can.toggle || can.select || can.expand)),
            _ => true,
        };
        if !useful {
            return None;
        }
        let password = protected(el, matches!(role, Role::Field | Role::Document) || can.set_text);
        if password {
            can.set_text = false;
        }
        let on = is_on(el);
        Some(Element {
            id: 0,
            role,
            name,
            automation_id: string(el, UIA_AutomationIdPropertyId).chars().take(NAME).collect(),
            help,
            in_dialog: place.dialog,
            web: place.web,
            rect,
            enabled: place.usable && el.CachedIsEnabled().is_ok_and(|b| b.as_bool()),
            focused: el.CachedHasKeyboardFocus().is_ok_and(|b| b.as_bool()),
            password,
            filled: false,
            on,
            can,
        })
    }
}

/// Whether a field holds text. Asks for its length or first character where the control allows it,
/// and otherwise drops the text at once. Must never be called for a protected field.
pub fn filled(el: &IUIAutomationElement, role: Role) -> bool {
    unsafe {
        let native = el.CachedNativeWindowHandle().unwrap_or_default();
        if !native.is_invalid() && classic_edit(&win::class(native)) {
            let mut n = 0usize;
            SendMessageTimeoutW(native, WM_GETTEXTLENGTH, None, None, SMTO_ABORTIFHUNG, 200, Some(&mut n));
            return n > 0;
        }
        if yes(el, UIA_IsTextPatternAvailablePropertyId) == Some(true) {
            let first = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).and_then(|t| t.DocumentRange()?.GetText(1));
            if let Ok(t) = first {
                return t.as_wide().iter().any(|c| *c != 13 && *c != 10);
            }
        }
        if role == Role::Dropdown || yes(el, UIA_IsValuePatternAvailablePropertyId) != Some(true) {
            return false;
        }
        el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).and_then(|v| v.CurrentValue()).is_ok_and(|v| !v.is_empty())
    }
}

/// Some old controls give their contents as their name; those names must not leave this crate.
pub fn name_is_content(el: &IUIAutomationElement, name: &str) -> bool {
    let value = unsafe { el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).and_then(|v| v.CurrentValue()) };
    value.is_ok_and(|v| !name.is_empty() && clean(&v.to_string()) == name)
}

fn clean(s: &str) -> String {
    cut(s, NAME)
}

/// What a control is called. Text on a web page is kept longer, because it is there to be read.
fn named(raw: &str, role: Role, place: &Place) -> String {
    if role == Role::Text && place.web { cut(raw, PARAGRAPH) } else { label(raw) }
}

fn cut(s: &str, most: usize) -> String {
    let mut out = String::with_capacity(s.len().min(most));
    for w in s.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
        if out.len() > most {
            return out.chars().take(most).collect();
        }
    }
    out
}

pub fn label(raw: &str) -> String {
    without_shortcut(&clean(raw))
}

/// "Bold (Ctrl+B)" becomes "Bold".
fn without_shortcut(name: &str) -> String {
    let hint = name.strip_suffix(')').and_then(|n| n.rfind('('));
    if let Some(at) = hint {
        let inside = name[at + 1..].to_lowercase();
        if at > 0 && ["ctrl+", "alt+", "shift+", "win+"].iter().any(|m| inside.starts_with(m)) {
            return name[..at].trim_end().into();
        }
    }
    name.into()
}

pub struct Fnv(pub u64);

impl Fnv {
    pub fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    pub fn add(&mut self, bytes: &[u8]) {
        for b in bytes.iter().chain(&[0xff]) {
            self.0 = (self.0 ^ *b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
    /// Any run of digits counts as the same, so "12:03" and "12:04" are equal.
    fn words(&mut self, s: &str) {
        let mut last = false;
        for c in s.bytes() {
            let digit = c.is_ascii_digit();
            if !(digit && last) {
                self.add(&[if digit { b'#' } else { c }]);
            }
            last = digit;
        }
        self.add(&[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_tidied() {
        assert_eq!(clean("  a\r\n\tb\u{7} c "), "a b c");
        assert_eq!(without_shortcut("Bold (Ctrl+B)"), "Bold");
        assert_eq!(without_shortcut("Save as (Ctrl+Shift+S)"), "Save as");
        assert_eq!(without_shortcut("Total (net)"), "Total (net)");
        assert_eq!(without_shortcut("(Ctrl+B)"), "(Ctrl+B)");
        assert_eq!(clean(&"é".repeat(500)).chars().count(), NAME);
    }

    #[test]
    fn a_clock_settles_but_a_label_does_not() {
        let h = |s: &str| {
            let mut f = Fnv::new();
            f.words(s);
            f.0
        };
        assert_eq!(h("Clock 12:03:09"), h("Clock 12:03:10"));
        assert_eq!(h("9 left"), h("10 left"));
        assert_ne!(h("Saved"), h("Not saved"));
    }

    #[test]
    fn pages_and_loading_words() {
        assert!(web_kind("Chrome", "") && web_kind("Gecko", "") && web_kind("", "Internet Explorer_Server"));
        assert!(!web_kind("XAML", "RichEditBox") && !web_kind("Win32", "Edit"));
        assert!(says_loading("Loading…") && says_loading("Loading photos...") && says_loading("Please wait"));
        assert!(!says_loading("Loading dock") && !says_loading("Downloads"));
    }
}
