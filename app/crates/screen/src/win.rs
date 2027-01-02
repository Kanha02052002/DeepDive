//! Top-level windows: which exist, whose they are, and whether they answer.

use crate::snap::Fnv;
use deepdive_types::{Frame, ScreenError, Window, WindowId};
use std::ffi::c_void;
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::*,
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        System::Threading::*,
        UI::WindowsAndMessaging::*,
    },
};

pub fn hwnd(id: WindowId) -> HWND {
    HWND(id as *mut c_void)
}

pub fn id(h: HWND) -> WindowId {
    h.0 as WindowId
}

pub struct Top {
    pub h: HWND,
    pub pid: u32,
    pub title: String,
    pub class: String,
    pub style: u32,
    pub ex: u32,
}

fn text(read: impl Fn(&mut [u16]) -> i32) -> String {
    let mut b = [0u16; 400];
    let n = read(&mut b).clamp(0, 400) as usize;
    String::from_utf16_lossy(&b[..n])
}

pub fn class(h: HWND) -> String {
    text(|b| unsafe { GetClassNameW(h, b) })
}

pub fn title(h: HWND) -> String {
    text(|b| unsafe { GetWindowTextW(h, b) })
}

pub fn pid(h: HWND) -> u32 {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
    p
}

/// The captions of a window and the child windows in it, as one number. Windows answers this itself, so the
/// app is not disturbed, and what is typed in a field is not part of it.
pub fn captions(h: HWND) -> u64 {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let sum = &mut *(l.0 as *mut Fnv);
        sum.add(&[IsWindowVisible(h).as_bool() as u8]);
        if !crate::snap::classic_edit(&class(h)) {
            sum.add(title(h).as_bytes());
        }
        TRUE
    }
    let mut sum = Fnv::new();
    sum.add(title(h).as_bytes());
    let _ = unsafe { EnumChildWindows(h, Some(each), LPARAM(&mut sum as *mut _ as isize)) };
    sum.0
}

/// The visible windows inside a window, outer ones first.
pub fn inside(h: HWND) -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        if IsWindowVisible(h).as_bool() {
            (*(l.0 as *mut Vec<HWND>)).push(h);
        }
        TRUE
    }
    let mut all: Vec<HWND> = vec![];
    let _ = unsafe { EnumChildWindows(h, Some(each), LPARAM(&mut all as *mut _ as isize)) };
    all
}

pub fn exists(h: HWND) -> bool {
    unsafe { IsWindow(h).as_bool() }
}

pub fn enabled(h: HWND) -> bool {
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(h).as_bool() }
}

pub fn minimised(h: HWND) -> bool {
    unsafe { IsIconic(h).as_bool() }
}

fn owner(h: HWND) -> HWND {
    unsafe { GetWindow(h, GW_OWNER) }.unwrap_or_default()
}

/// `h` is `root`, or a dialog or menu that belongs to it, whichever process made it.
pub fn belongs(mut h: HWND, root: HWND) -> bool {
    for _ in 0..8 {
        if h == root {
            return true;
        }
        if h.is_invalid() {
            break;
        }
        h = owner(h);
    }
    false
}

fn cloaked(h: HWND) -> bool {
    let mut v = 0u32;
    let _ = unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut v as *mut _ as *mut c_void, 4) };
    v != 0
}

/// Visible top-level windows, front to back.
pub fn tops() -> Vec<Top> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let all = &mut *(l.0 as *mut Vec<HWND>);
        if IsWindowVisible(h).as_bool() && !cloaked(h) {
            all.push(h);
        }
        TRUE
    }
    let mut all: Vec<HWND> = Vec::with_capacity(64);
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize)) };
    all.into_iter()
        .map(|h| Top {
            h,
            pid: pid(h),
            title: title(h),
            class: class(h),
            style: unsafe { GetWindowLongW(h, GWL_STYLE) } as u32,
            ex: unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32,
        })
        .collect()
}

pub fn program(pid: u32) -> String {
    let mut b = [0u16; 1024];
    let mut n = b.len() as u32;
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if !ok {
            return String::new();
        }
    }
    let path = String::from_utf16_lossy(&b[..n as usize]);
    let file = path.rsplit('\\').next().unwrap_or("");
    let cut = file.len().saturating_sub(4);
    if file.is_char_boundary(cut) && file[cut..].eq_ignore_ascii_case(".exe") { file[..cut].into() } else { file.into() }
}

/// Store apps live inside a window of ApplicationFrameHost; the name that matters is the app inside.
fn hosted(h: HWND) -> Option<u32> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let found = &mut *(l.0 as *mut (u32, u32));
        let p = pid(h);
        if p != found.0 && class(h) == "Windows.UI.Core.CoreWindow" {
            found.1 = p;
            return FALSE;
        }
        TRUE
    }
    let mut found = (pid(h), 0u32);
    let _ = unsafe { EnumChildWindows(h, Some(each), LPARAM(&mut found as *mut _ as isize)) };
    if found.1 != 0 {
        return Some(found.1);
    }
    // While minimised, the app's own window is set free. It keeps the title, and rules about apps must still
    // know whose it is.
    let (name, mut last, mut pids) = (title(h), HWND::default(), Vec::new());
    while let Ok(w) = unsafe { FindWindowExW(None, last, windows::core::w!("Windows.UI.Core.CoreWindow"), None) } {
        if !name.is_empty() && title(w) == name && !pids.contains(&pid(w)) {
            pids.push(pid(w));
        }
        last = w;
    }
    let [first, rest @ ..] = &pids[..] else { return None };
    rest.iter().all(|p| program(*p) == program(*first)).then_some(*first)
}

/// A store app's frame that has no app in it yet, so it is not known whose window it is.
pub fn unfilled(h: HWND) -> bool {
    class(h) == "ApplicationFrameWindow" && hosted(h).is_none()
}

pub fn describe(h: HWND) -> Window {
    let mut p = pid(h);
    if class(h) == "ApplicationFrameWindow" {
        p = hosted(h).unwrap_or(p);
    }
    Window { id: id(h), title: title(h), app: program(p), pid: p, owner: id(owner(h)) }
}

fn listed(t: &Top) -> bool {
    let overlay = t.ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 != 0 && t.ex & WS_EX_APPWINDOW.0 == 0;
    !t.title.is_empty() && !overlay && t.pid != std::process::id() && !matches!(t.class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd")
}

/// A window of DeepDive itself, in this process or another. It is never read, driven or put back: an action
/// must not be able to answer DeepDive's own questions.
pub fn is_ours(h: HWND) -> bool {
    pid(h) == std::process::id() || ours(&describe(h))
}

fn ours(w: &Window) -> bool {
    w.app.eq_ignore_ascii_case("deepdive") || w.app.eq_ignore_ascii_case("deepdive-app")
}

/// What a person would call their open windows, front to back.
pub fn list() -> Vec<Window> {
    tops().iter().filter(|t| listed(t)).map(|t| describe(t.h)).filter(|w| !ours(w)).collect()
}

pub fn front() -> Option<Window> {
    let h = unsafe { GetForegroundWindow() };
    if tops().iter().any(|t| t.h == h && listed(t)) {
        let w = describe(h);
        if !ours(&w) {
            return Some(w);
        }
    }
    list().into_iter().find(|w| !minimised(hwnd(w.id)))
}

pub fn frame(h: HWND, how: Frame) -> Result<(), ScreenError> {
    if !exists(h) {
        return Err(ScreenError::Closed);
    }
    if !enabled(h) {
        return Err(ScreenError::Blocked);
    }
    unsafe {
        match how {
            // Only asks, so the app can still offer to save.
            Frame::Close => PostMessageW(h, WM_CLOSE, None, None).map_err(|e| ScreenError::Failed(format!("Windows would not pass that on ({:#010x})", e.code().0))),
            _ => {
                let _ = ShowWindowAsync(h, match how { Frame::Minimise => SW_MINIMIZE, Frame::Maximise => SW_MAXIMIZE, _ => SW_RESTORE });
                Ok(())
            }
        }
    }
}

/// The taskbar's own "minimise everything".
pub fn show_desktop() -> Result<(), ScreenError> {
    const MINIMISE_ALL: usize = 419;
    unsafe {
        let bar = FindWindowW(windows::core::w!("Shell_TrayWnd"), None).map_err(|_| ScreenError::Failed("the taskbar was not found".into()))?;
        PostMessageW(bar, WM_COMMAND, WPARAM(MINIMISE_ALL), None).map_err(|_| ScreenError::Failed("the taskbar did not take it".into()))
    }
}

pub fn lock() -> Result<(), ScreenError> {
    unsafe { windows::Win32::System::Shutdown::LockWorkStation() }.map_err(|_| ScreenError::Failed("Windows did not lock".into()))
}

/// The window's thread is taking messages. A program that Windows already calls hung fails at once.
pub fn answers(h: HWND, ms: u32) -> bool {
    unsafe {
        SetLastError(ERROR_SUCCESS);
        SendMessageTimeoutW(h, WM_NULL, None, None, SMTO_ABORTIFHUNG, ms.max(1), None).0 != 0
            // Programs running as administrator refuse the question; that is not the same as hanging.
            || GetLastError() == ERROR_ACCESS_DENIED
    }
}

/// Typing here runs commands, so it is refused whatever was asked.
pub fn is_terminal(app: &str, class: &str, control: &str) -> bool {
    const APPS: [&str; 22] = [
        "windowsterminal", "cmd", "powershell", "pwsh", "conhost", "openconsole", "wsl", "wslhost", "bash", "ubuntu", "mintty",
        "alacritty", "wezterm-gui", "conemu", "conemu64", "putty", "kitty", "tabby", "hyper", "warp", "rio", "powershell_ise",
    ];
    const CLASSES: [&str; 5] = ["consolewindowclass", "cascadia_hosting_window_class", "pseudoconsolewindow", "mintty", "virtualconsoleclass"];
    let control = control.to_lowercase();
    APPS.contains(&app.to_lowercase().as_str())
        || CLASSES.contains(&class.to_lowercase().as_str())
        || control.contains("xterm")
        || control.contains("termcontrol")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_are_known() {
        assert!(is_terminal("WindowsTerminal", "", ""));
        assert!(is_terminal("x", "ConsoleWindowClass", ""));
        assert!(is_terminal("Code", "Chrome_WidgetWin_1", "xterm-helper-textarea"));
        assert!(!is_terminal("notepad", "Notepad", "RichEditD2DPT"));
    }
}
