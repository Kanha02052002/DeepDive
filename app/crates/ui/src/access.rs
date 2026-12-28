//! Tells screen readers what the island and the settings hold. Windows asks for this only when such a program is running;
//! until then nothing here is created. Everything is answered from a plain list, never from the live state.

#![allow(non_upper_case_globals)]

use crate::paint::R;
use crate::scene::{Item, Key, Look, What};
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::VT_I4;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_NULL};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    Button,
    Choice(bool),
    Switch(bool),
    /// Opens a list below it; true while that is open.
    List(bool),
    Words,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub key: Key,
    pub name: String,
    pub role: Role,
    /// In screen pixels.
    pub at: R,
    pub enabled: bool,
    pub focused: bool,
}

impl Node {
    fn id(&self) -> i32 {
        id(self.key)
    }
}

fn id(k: Key) -> i32 {
    let h = k.0.bytes().fold(0x811C9DC5u32, |h, b| (h ^ b as u32).wrapping_mul(0x01000193));
    ((h ^ k.1.wrapping_mul(0x9E3779B1)) & 0x7FFF_FFFF) as i32
}

#[derive(Default)]
struct Tree {
    nodes: Vec<Node>,
    asked: bool,
    root: Option<IRawElementProviderSimple>,
}

/// A press asked for by an assistive program, waiting to be handled like a click.
pub struct Press {
    pub window: isize,
    pub key: Key,
    pub focus: bool,
}

thread_local! {
    static TREES: RefCell<HashMap<isize, Tree>> = RefCell::default();
    static PRESSES: RefCell<Vec<Press>> = RefCell::default();
}

pub fn take_presses() -> Vec<Press> {
    PRESSES.take()
}

/// Describes drawn items. `x`, `y` is where their measurements start on the screen.
pub fn describe(items: &[Item], x: f32, y: f32, focus: Option<Key>) -> Vec<Node> {
    items
        .iter()
        // A switch already carries the words beside it.
        .filter(|i| i.key.0 != "label")
        .filter_map(|i| {
            let (name, role) = match &i.what {
                What::Text { lines, .. } => (lines.join(" "), Role::Words),
                What::Button { label, look, .. } => (
                    label.replace('\n', " "),
                    match look {
                        Look::Pick(on) | Look::Nav(_, on) => Role::Choice(*on),
                        Look::Switch(on) | Look::Toggle(on) => Role::Switch(*on),
                        Look::Value(open) | Look::Mode(open) => Role::List(*open),
                        _ => Role::Button,
                    },
                ),
                What::Hit(name) => (name.clone(), Role::Button),
                What::Tap { name, .. } => (name.to_string(), Role::Button),
                What::Send(_) => ("Send".into(), Role::Button),
                What::Words { lines, .. } => (lines.join(" "), Role::Words),
                What::Chip { name, place, end, on, .. } => {
                    let all = [name.as_str(), place, end].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>();
                    (all.join(", "), if i.act.is_some() { Role::Choice(*on) } else { Role::Words })
                }
                What::Bubble { count, .. } => (count.clone(), Role::Button),
                What::Entry { name, help, on, .. } => {
                    let name = if help.is_empty() { name.clone() } else { format!("{name}, {help}") };
                    (name, on.map_or(Role::Button, Role::Choice))
                }
                _ => return None,
            };
            let name = if i.say.is_empty() { name } else { i.say.clone() };
            let at = i.clip.unwrap_or(i.at);
            Some(Node { key: i.key, name, role, at: R::new(at.x + x, at.y + y, at.w, at.h), enabled: !i.off, focused: focus == Some(i.key) })
        })
        .collect()
}

pub fn update(window: HWND, nodes: Vec<Node>) {
    let told = TREES.with_borrow_mut(|t| {
        let t = t.entry(window.0 as isize).or_default();
        let names = |n: &[Node]| n.iter().map(|n| n.id()).collect::<Vec<_>>();
        let changed = names(&t.nodes) != names(&nodes);
        let focus = nodes.iter().find(|n| n.focused).map(|n| n.id());
        let moved = focus.is_some() && t.nodes.iter().find(|n| n.focused).map(|n| n.id()) != focus;
        t.nodes = nodes;
        t.asked.then(|| (changed.then(|| t.root.clone()).flatten(), moved.then_some(focus).flatten()))
    });
    let Some((changed, focus)) = told else { return };
    unsafe {
        if let Some(root) = changed {
            let _ = UiaRaiseStructureChangedEvent(&root, StructureChangeType_ChildrenInvalidated, std::ptr::null_mut(), 0);
        }
        if let Some(id) = focus {
            let p: IRawElementProviderSimple = Part { window: window.0 as isize, id }.into();
            let _ = UiaRaiseAutomationEvent(&p, UIA_AutomationFocusChangedEventId);
        }
    }
}

pub fn forget(window: HWND) {
    TREES.with_borrow_mut(|t| t.remove(&(window.0 as isize)));
}

/// Has a screen reader say something, if one is listening.
pub fn tell(window: HWND, text: &str, now: bool) {
    let root = TREES.with_borrow(|t| t.get(&(window.0 as isize)).filter(|t| t.asked).and_then(|t| t.root.clone()));
    if let Some(root) = root {
        let how = if now { NotificationProcessing_ImportantMostRecent } else { NotificationProcessing_MostRecent };
        unsafe {
            let _ = UiaRaiseNotificationEvent(&root, NotificationKind_Other, how, &BSTR::from(text), &BSTR::from("deepdive"));
        }
    }
}

/// The answer to `WM_GETOBJECT`, or nothing if it asked for something else.
pub fn object(window: HWND, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    if l.0 as i32 != UiaRootObjectId {
        return None;
    }
    let root = TREES.with_borrow_mut(|t| {
        let t = t.entry(window.0 as isize).or_default();
        t.asked = true;
        t.root.get_or_insert_with(|| Root { window: window.0 as isize }.into()).clone()
    });
    Some(unsafe { UiaReturnRawElementProvider(window, w, l, &root) })
}

fn node(window: isize, id: i32) -> Result<Node> {
    TREES.with_borrow(|t| t.get(&window).and_then(|t| t.nodes.iter().find(|n| n.id() == id).cloned())).ok_or(Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32)))
}

fn ids(window: isize) -> Vec<i32> {
    TREES.with_borrow(|t| t.get(&window).map(|t| t.nodes.iter().map(|n| n.id()).collect()).unwrap_or_default())
}

fn part(window: isize, id: Option<i32>) -> Result<IRawElementProviderFragment> {
    id.map(|id| Part { window, id }.into()).ok_or(Error::empty())
}

fn nothing<T>() -> Result<T> {
    Err(Error::empty())
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot)]
struct Root {
    window: isize,
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IInvokeProvider, IToggleProvider, ISelectionItemProvider, IExpandCollapseProvider)]
struct Part {
    window: isize,
    id: i32,
}

const OPTIONS: ProviderOptions = ProviderOptions(ProviderOptions_ServerSideProvider.0 | ProviderOptions_UseComThreading.0);

impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(OPTIONS)
    }
    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> Result<IUnknown> {
        nothing()
    }
    fn GetPropertyValue(&self, p: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(match p {
            UIA_NamePropertyId => "DeepDive".into(),
            UIA_ControlTypePropertyId => UIA_PaneControlTypeId.0.into(),
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => true.into(),
            _ => VARIANT::default(),
        })
    }
    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(HWND(self.window as _)) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, d: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let all = ids(self.window);
        match d {
            NavigateDirection_FirstChild => part(self.window, all.first().copied()),
            NavigateDirection_LastChild => part(self.window, all.last().copied()),
            _ => nothing(),
        }
    }
    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        nothing()
    }
    fn BoundingRectangle(&self) -> Result<UiaRect> {
        Ok(UiaRect::default()) // Windows fills this in from the window itself
    }
    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        nothing()
    }
    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }
    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        unsafe { self.cast() }
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let hit = TREES.with_borrow(|t| {
            let nodes = &t.get(&self.window)?.nodes;
            nodes.iter().rev().find(|n| n.at.has(x as f32, y as f32)).map(|n| n.id())
        });
        part(self.window, hit)
    }
    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let hit = TREES.with_borrow(|t| t.get(&self.window)?.nodes.iter().find(|n| n.focused).map(|n| n.id()));
        part(self.window, hit)
    }
}

impl IRawElementProviderSimple_Impl for Part_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(OPTIONS)
    }
    fn GetPatternProvider(&self, p: UIA_PATTERN_ID) -> Result<IUnknown> {
        let n = node(self.window, self.id)?;
        let has = match n.role {
            Role::Button => p == UIA_InvokePatternId,
            Role::Choice(_) => p == UIA_SelectionItemPatternId || p == UIA_InvokePatternId,
            Role::Switch(_) => p == UIA_TogglePatternId,
            Role::List(_) => p == UIA_ExpandCollapsePatternId || p == UIA_InvokePatternId,
            Role::Words => false,
        };
        if has { unsafe { self.cast() } } else { nothing() }
    }
    fn GetPropertyValue(&self, p: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let n = node(self.window, self.id)?;
        let acts = n.role != Role::Words;
        Ok(match p {
            UIA_NamePropertyId => n.name.as_str().into(),
            UIA_ControlTypePropertyId => match n.role {
                Role::Button | Role::Switch(_) | Role::List(_) => UIA_ButtonControlTypeId.0,
                Role::Choice(_) => UIA_RadioButtonControlTypeId.0,
                Role::Words => UIA_TextControlTypeId.0,
            }
            .into(),
            UIA_AutomationIdPropertyId => format!("{} {}", n.key.0, n.key.1).as_str().into(),
            UIA_IsEnabledPropertyId => n.enabled.into(),
            UIA_IsKeyboardFocusablePropertyId => acts.into(),
            UIA_HasKeyboardFocusPropertyId => n.focused.into(),
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => true.into(),
            _ => VARIANT::default(),
        })
    }
    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        nothing()
    }
}

impl IRawElementProviderFragment_Impl for Part_Impl {
    fn Navigate(&self, d: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let all = ids(self.window);
        let i = all.iter().position(|i| *i == self.id);
        match (d, i) {
            (NavigateDirection_Parent, _) => {
                let root: IRawElementProviderFragment = Root { window: self.window }.into();
                Ok(root)
            }
            (NavigateDirection_NextSibling, Some(i)) => part(self.window, all.get(i + 1).copied()),
            (NavigateDirection_PreviousSibling, Some(i)) if i > 0 => part(self.window, all.get(i - 1).copied()),
            _ => nothing(),
        }
    }
    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        unsafe {
            let a = SafeArrayCreateVector(VT_I4, 0, 2);
            if a.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            for (i, v) in [UiaAppendRuntimeId as i32, self.id].iter().enumerate() {
                SafeArrayPutElement(a, &(i as i32), v as *const i32 as _)?;
            }
            Ok(a)
        }
    }
    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let r = node(self.window, self.id)?.at;
        Ok(UiaRect { left: r.x as f64, top: r.y as f64, width: r.w as f64, height: r.h as f64 })
    }
    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        nothing()
    }
    fn SetFocus(&self) -> Result<()> {
        press(self.window, node(self.window, self.id)?, true)
    }
    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Root { window: self.window }.into())
    }
}

/// Handled later on the ordinary path, so a question ignores a press that comes too early whoever makes it.
fn press(window: isize, n: Node, focus: bool) -> Result<()> {
    if !n.enabled {
        return Err(Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTENABLED as i32)));
    }
    PRESSES.with_borrow_mut(|p| p.push(Press { window, key: n.key, focus }));
    unsafe { PostMessageW(HWND(window as _), WM_NULL, WPARAM(0), LPARAM(0)) }
}

impl IInvokeProvider_Impl for Part_Impl {
    fn Invoke(&self) -> Result<()> {
        press(self.window, node(self.window, self.id)?, false)
    }
}

impl IExpandCollapseProvider_Impl for Part_Impl {
    fn Expand(&self) -> Result<()> {
        let n = node(self.window, self.id)?;
        if n.role == Role::List(false) { press(self.window, n, false) } else { Ok(()) }
    }
    fn Collapse(&self) -> Result<()> {
        let n = node(self.window, self.id)?;
        if n.role == Role::List(true) { press(self.window, n, false) } else { Ok(()) }
    }
    fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
        Ok(if node(self.window, self.id)?.role == Role::List(true) { ExpandCollapseState_Expanded } else { ExpandCollapseState_Collapsed })
    }
}

impl IToggleProvider_Impl for Part_Impl {
    fn Toggle(&self) -> Result<()> {
        press(self.window, node(self.window, self.id)?, false)
    }
    fn ToggleState(&self) -> Result<ToggleState> {
        Ok(if node(self.window, self.id)?.role == Role::Switch(true) { ToggleState_On } else { ToggleState_Off })
    }
}

impl ISelectionItemProvider_Impl for Part_Impl {
    fn Select(&self) -> Result<()> {
        press(self.window, node(self.window, self.id)?, false)
    }
    fn AddToSelection(&self) -> Result<()> {
        self.Select()
    }
    fn RemoveFromSelection(&self) -> Result<()> {
        Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)))
    }
    fn IsSelected(&self) -> Result<BOOL> {
        Ok((node(self.window, self.id)?.role == Role::Choice(true)).into())
    }
    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        nothing()
    }
}
