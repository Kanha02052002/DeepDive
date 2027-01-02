//! A small window for the tests: ordinary controls, slow ones, a hang and a dialog.
//! It prints what happened to it, so tests can check results without trusting the code under test.
//! Arguments: --clock --video --unaware (no DPI support) --hang-ms N --delay-ms N --many N (extra buttons)
//! --broken N (one part answers screen readers with an error, in one of several ways)
//! --fresh (may still come to the front once by itself)
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::*,
        System::Threading::Sleep,
        UI::{Controls::*, HiDpi::*, WindowsAndMessaging::*},
    },
};

static HANG: AtomicU32 = AtomicU32::new(3000);
static DELAY: AtomicU32 = AtomicU32::new(700);
static SAVED: AtomicU32 = AtomicU32::new(0);
static TICKS: AtomicU32 = AtomicU32::new(0);

fn say(s: impl std::fmt::Display) {
    println!("{s}");
    let _ = std::io::stdout().flush();
}

fn child(parent: HWND, class: PCWSTR, text: &str, style: u32, id: i32, x: i32, y: i32, w: i32, h: i32) -> HWND {
    unsafe {
        let style = WINDOW_STYLE(style | (WS_CHILD | WS_VISIBLE).0);
        let ex = if class == w!("EDIT") || class == w!("LISTBOX") { WS_EX_CLIENTEDGE } else { WINDOW_EX_STYLE(0) };
        let c = CreateWindowExW(ex, class, &HSTRING::from(text), style, x, y, w, h, parent, HMENU(id as _), None, None).unwrap();
        SendMessageW(c, WM_SETFONT, WPARAM(GetStockObject(DEFAULT_GUI_FONT).0 as usize), LPARAM(1));
        c
    }
}

/// A part of the window with controls of its own, as a browser inside a program has them. One of them gives errors.
mod broken {
    use super::*;
    use windows::Win32::System::{Com::SAFEARRAY, Ole::{SafeArrayCreateVector, SafeArrayPutElement}, Variant::VT_I4};
    use windows::Win32::UI::Accessibility::*;

    /// 1: a property, 2: what is inside, 3: its place, 4: what comes after it, 5: the whole frame.
    pub static HOW: AtomicU32 = AtomicU32::new(0);
    const NAMES: [&str; 6] = ["Frame", "First chat", "Stuck", "Send now", "Inside", "Deeper"];

    #[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot, IInvokeProvider)]
    pub struct Part {
        pub window: isize,
        pub id: usize,
    }

    fn part(window: isize, id: usize) -> Result<IRawElementProviderFragment> {
        Ok(Part { window, id }.into())
    }
    fn none<T>() -> Result<T> {
        Err(Error::empty())
    }
    fn fails(id: usize, how: u32) -> bool {
        id == 2 && HOW.load(Relaxed) == how
    }

    impl IRawElementProviderSimple_Impl for Part_Impl {
        fn ProviderOptions(&self) -> Result<ProviderOptions> {
            Ok(ProviderOptions(ProviderOptions_ServerSideProvider.0 | ProviderOptions_UseComThreading.0))
        }
        fn GetPatternProvider(&self, p: UIA_PATTERN_ID) -> Result<IUnknown> {
            if p == UIA_InvokePatternId && ![0, 2].contains(&self.id) { unsafe { self.cast() } } else { none() }
        }
        #[allow(non_upper_case_globals)]
        fn GetPropertyValue(&self, p: UIA_PROPERTY_ID) -> Result<VARIANT> {
            if fails(self.id, 1) || self.id == 0 && HOW.load(Relaxed) == 5 {
                return Err(E_FAIL.into());
            }
            Ok(match p {
                UIA_NamePropertyId => NAMES[self.id].into(),
                UIA_ControlTypePropertyId => if [0, 2].contains(&self.id) { UIA_GroupControlTypeId.0 } else { UIA_ButtonControlTypeId.0 }.into(),
                UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId | UIA_IsEnabledPropertyId => true.into(),
                _ => VARIANT::default(),
            })
        }
        fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
            if self.id == 0 { unsafe { UiaHostProviderFromHwnd(HWND(self.window as _)) } } else { none() }
        }
    }

    impl IRawElementProviderFragment_Impl for Part_Impl {
        #[allow(non_upper_case_globals)]
        fn Navigate(&self, d: NavigateDirection) -> Result<IRawElementProviderFragment> {
            if d == NavigateDirection_FirstChild && fails(self.id, 2) || d == NavigateDirection_NextSibling && fails(self.id, 4) {
                return Err(E_FAIL.into());
            }
            let to = match (self.id, d) {
                (0, NavigateDirection_FirstChild) => 1,
                (0, NavigateDirection_LastChild) => 3,
                (2, NavigateDirection_FirstChild | NavigateDirection_LastChild) => 4,
                (4, NavigateDirection_NextSibling) => 5,
                (5, NavigateDirection_PreviousSibling) => 4,
                (1 | 2, NavigateDirection_NextSibling) => self.id + 1,
                (2 | 3, NavigateDirection_PreviousSibling) => self.id - 1,
                (1..=3, NavigateDirection_Parent) => 0,
                (4 | 5, NavigateDirection_Parent) => 2,
                _ => return none(),
            };
            part(self.window, to)
        }
        fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
            if self.id == 0 {
                return none();
            }
            unsafe {
                let a = SafeArrayCreateVector(VT_I4, 0, 2);
                for (i, v) in [UiaAppendRuntimeId as i32, self.id as i32].iter().enumerate() {
                    SafeArrayPutElement(a, &(i as i32), v as *const i32 as _)?;
                }
                Ok(a)
            }
        }
        fn BoundingRectangle(&self) -> Result<UiaRect> {
            if fails(self.id, 3) {
                return Err(E_FAIL.into());
            }
            let mut r = RECT::default();
            unsafe { GetWindowRect(HWND(self.window as _), &mut r)? };
            Ok(UiaRect { left: r.left as f64, top: r.top as f64 + 4.0 * self.id as f64, width: 60.0, height: 4.0 })
        }
        fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
            none()
        }
        fn SetFocus(&self) -> Result<()> {
            Ok(())
        }
        fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
            Ok(Part { window: self.window, id: 0 }.into())
        }
    }

    impl IRawElementProviderFragmentRoot_Impl for Part_Impl {
        fn ElementProviderFromPoint(&self, _: f64, _: f64) -> Result<IRawElementProviderFragment> {
            none()
        }
        fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
            none()
        }
    }

    impl IInvokeProvider_Impl for Part_Impl {
        fn Invoke(&self) -> Result<()> {
            say(format!("invoked {}", NAMES[self.id]));
            Ok(())
        }
    }

    pub extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if m == WM_GETOBJECT && l.0 as i32 == UiaRootObjectId {
            let p: IRawElementProviderSimple = Part { window: h.0 as isize, id: 0 }.into();
            return unsafe { UiaReturnRawElementProvider(h, w, l, &p) };
        }
        unsafe { DefWindowProcW(h, m, w, l) }
    }
}

fn item(h: HWND, id: i32) -> HWND {
    unsafe { GetDlgItem(h, id).unwrap_or_default() }
}

fn checked(h: HWND, id: i32) -> bool {
    unsafe { SendMessageW(item(h, id), BM_GETCHECK, None, None).0 == 1 }
}

extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_CREATE => {
                let b = |t: &str, id, x, y| child(h, w!("BUTTON"), t, WS_TABSTOP.0, id, x, y, 110, 26);
                b("Save", 101, 10, 10);
                child(h, w!("STATIC"), "Not saved", 0, 120, 130, 15, 120, 20);
                child(h, w!("BUTTON"), "Remember me", BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0, 102, 10, 45, 110, 20);
                for (i, t) in ["Red", "Green", "Blue"].iter().enumerate() {
                    let group = if i == 0 { WS_GROUP.0 } else { 0 };
                    child(h, w!("BUTTON"), t, BS_AUTORADIOBUTTON as u32 | group, 103 + i as i32, 10 + 70 * i as i32, 70, 65, 20);
                }
                SendMessageW(item(h, 104), BM_SETCHECK, WPARAM(1), None);
                child(h, w!("STATIC"), "Name", WS_GROUP.0, 106, 10, 100, 60, 20);
                child(h, w!("EDIT"), "", ES_AUTOHSCROLL as u32 | WS_TABSTOP.0, 107, 80, 98, 170, 22);
                child(h, w!("STATIC"), "Password", 0, 108, 10, 128, 60, 20);
                child(h, w!("EDIT"), "hunter2", ES_PASSWORD as u32 | WS_TABSTOP.0, 109, 80, 126, 170, 22);
                let list = child(h, w!("LISTBOX"), "", LBS_NOTIFY as u32 | WS_VSCROLL.0, 110, 10, 155, 110, 100);
                for i in 1..=30 {
                    SendMessageW(list, LB_ADDSTRING, None, LPARAM(HSTRING::from(format!("Item {i}")).as_ptr() as isize));
                }
                child(h, w!("STATIC"), "Size", 0, 121, 130, 155, 60, 18);
                let combo = child(h, w!("COMBOBOX"), "", CBS_DROPDOWNLIST as u32 | WS_VSCROLL.0, 111, 130, 175, 120, 120);
                for t in ["Small", "Medium", "Large"] {
                    SendMessageW(combo, CB_ADDSTRING, None, LPARAM(HSTRING::from(t).as_ptr() as isize));
                }
                SendMessageW(combo, CB_SETCURSEL, WPARAM(0), None);
                b("Load with bar", 112, 270, 10);
                b("Load quietly", 113, 270, 42);
                b("Hang", 114, 270, 74);
                b("Open dialog", 115, 270, 106);
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(b("Archive", 118, 270, 138), false);
                child(h, w!("STATIC"), "Notes", 0, 116, 130, 205, 60, 18);
                child(h, w!("EDIT"), "first line\r\nsecond line", (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32 | WS_VSCROLL.0, 117, 130, 222, 250, 50);
                child(h, w!("STATIC"), "Draft", 0, 123, 200, 205, 60, 18);
                // A rich edit control under another name, so it is not treated as a classic one.
                let rich: HINSTANCE = LoadLibraryW(w!("Msftedit.dll")).unwrap_or_default().into();
                let mut own = WNDCLASSW::default();
                let _ = GetClassInfoW(rich, w!("RICHEDIT50W"), &mut own);
                own.lpszClassName = w!("deepdive_box");
                RegisterClassW(&own);
                child(h, w!("deepdive_box"), "", ES_MULTILINE as u32 | WS_BORDER.0 | WS_TABSTOP.0, 122, 270, 172, 110, 20);
                child(h, w!("STATIC"), "", 0, 119, 270, 193, 110, 14);
            }
            WM_COMMAND => {
                let (id, code) = ((w.0 & 0xffff) as i32, (w.0 >> 16) as u32);
                match id {
                    101 => {
                        let n = SAVED.fetch_add(1, Relaxed) + 1;
                        let _ = SetWindowTextW(item(h, 120), &HSTRING::from(format!("Saved {n} times")));
                        say(format!("save {n}"));
                    }
                    102 => say(format!("check {}", checked(h, 102))),
                    103..=105 if code == BN_CLICKED => {
                        let on = (103..=105).find(|i| checked(h, *i)).unwrap_or(0);
                        say(format!("radio {on}"))
                    }
                    107 if code == EN_CHANGE => say("name changed"),
                    110 if code == LBN_SELCHANGE => say(format!("list {}", SendMessageW(item(h, 110), LB_GETCURSEL, None, None).0)),
                    110 if code == LBN_DBLCLK => say("list double"),
                    111 if code == CBN_SELCHANGE => say(format!("combo {}", SendMessageW(item(h, 111), CB_GETCURSEL, None, None).0)),
                    112 => {
                        let bar = child(h, PROGRESS_CLASSW, "", 0, 130, 270, 207, 110, 12);
                        SendMessageW(bar, PBM_SETPOS, WPARAM(30), None);
                        SetTimer(h, 1, DELAY.load(Relaxed), None);
                    }
                    113 => {
                        let _ = SetWindowTextW(item(h, 119), w!("Loading..."));
                        SetTimer(h, 2, DELAY.load(Relaxed), None);
                    }
                    114 => {
                        say("hanging");
                        Sleep(HANG.load(Relaxed));
                        say("awake");
                    }
                    115 => {
                        say("dialog open");
                        let r = MessageBoxW(h, w!("Keep the changes?"), w!("Question"), MB_YESNO);
                        say(format!("dialog {}", r.0));
                    }
                    131 | 132 => say(format!("late {id}")),
                    _ => {}
                }
            }
            WM_TIMER => match w.0 {
                1 => {
                    let _ = KillTimer(h, 1);
                    let _ = DestroyWindow(item(h, 130));
                    child(h, w!("BUTTON"), "Ready now", 0, 131, 10, 262, 110, 24);
                    say("bar done");
                }
                2 => {
                    let _ = KillTimer(h, 2);
                    let _ = SetWindowTextW(item(h, 119), w!(""));
                    child(h, w!("BUTTON"), "Quiet result", 0, 132, 140, 262, 110, 24);
                    say("quiet done");
                }
                n => {
                    let t = TICKS.fetch_add(1, Relaxed);
                    let s = if n == 3 { format!("Clock 12:{:02}:{:02}", t / 60 % 60, t % 60) } else { format!("Frame {}", [t / 676 % 26, t / 26 % 26, t % 26].map(|n| (b'a' + n as u8) as char).iter().collect::<String>()) };
                    let _ = SetWindowTextW(item(h, 119), &HSTRING::from(s));
                }
            },
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, w, l),
        }
        LRESULT(0)
    }
}

fn main() -> Result<()> {
    unsafe {
        let args: Vec<String> = std::env::args().collect();
        let has = |a: &str| args.iter().any(|x| x == a);
        let number = |a: &str| args.iter().position(|x| x == a).and_then(|i| args.get(i + 1)?.parse().ok());
        if let Some(n) = number("--hang-ms") { HANG.store(n, Relaxed) }
        if let Some(n) = number("--delay-ms") { DELAY.store(n, Relaxed) }
        SetProcessDpiAwarenessContext(if has("--unaware") { DPI_AWARENESS_CONTEXT_UNAWARE } else { DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 })?;
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: 8, dwICC: ICC_PROGRESS_CLASS });
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: inst,
            lpszClassName: w!("deepdive_test"),
            hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as _),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class);
        // Behind everything else and never activated: the person may be working.
        let h = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_APPWINDOW, w!("deepdive_test"), w!("DeepDive test window"), WS_OVERLAPPEDWINDOW, 700, 350, 420, 340, None, None, inst, None)?;
        SetWindowPos(h, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW)?;
        if has("--fresh") { SetWindowLongW(h, GWL_EXSTYLE, WS_EX_APPWINDOW.0 as i32); }
        for i in 0..number("--many").unwrap_or(0) as i32 {
            child(h, w!("BUTTON"), &format!("Extra {i}"), 0, 1000 + i, 4 * (i % 90), 285 + i / 90 * 4, 4, 4);
        }
        if let Some(n) = number("--broken") {
            broken::HOW.store(n, Relaxed);
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(broken::proc), hInstance: inst, lpszClassName: w!("deepdive_frame"), ..Default::default() });
            child(h, w!("deepdive_frame"), "", 0, 140, 300, 262, 80, 30);
        }
        if has("--clock") { SetTimer(h, 3, 60, None); }
        if has("--video") { SetTimer(h, 4, 40, None); }
        say(format!("window {}", h.0 as isize));
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let at = (m.pt.x, m.pt.y);
            if matches!(m.message, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_KEYDOWN | WM_LBUTTONUP) {
                say(format!("mark {}", GetMessageExtraInfo().0));
            }
            match m.message {
                WM_LBUTTONDOWN => say(format!("down {} {}", at.0, at.1)),
                WM_LBUTTONUP => say(format!("up {} {}", at.0, at.1)),
                WM_LBUTTONDBLCLK => say(format!("double {} {}", at.0, at.1)),
                WM_RBUTTONUP => say(format!("right {} {}", at.0, at.1)),
                WM_MOUSEWHEEL => say(format!("wheel {}", (m.wParam.0 >> 16) as i16)),
                _ => {}
            }
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        Ok(())
    }
}
