//! Tries out a name in the real settings window, with made-up answers from the voice. Everything happens on a desktop of its
//! own that nobody sees, so it takes neither the screen nor the keyboard:
//!
//!     cargo test -p deepdive-ui --test names -- --ignored --nocapture

use deepdive_types::{config::Config, Command, Event};
use deepdive_ui::{Services, Ui};
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command as Run, Stdio};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[link(name = "user32")]
extern "system" {
    fn CreateDesktopW(name: *const u16, _: *const u16, _: *const u16, flags: u32, access: u32, _: *const u16) -> isize;
    fn SetThreadDesktop(desktop: isize) -> i32;
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let t = Instant::now();
    loop {
        if let Some(x) = f() {
            return x;
        }
        assert!(t.elapsed() < Duration::from_secs(5), "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

struct Eyes(IUIAutomation, HWND);

impl Eyes {
    fn all(&self) -> Vec<(String, IUIAutomationElement)> {
        unsafe {
            let Ok(root) = self.0.ElementFromHandle(self.1) else { return Vec::new() };
            let Ok(found) = root.FindAll(TreeScope_Descendants, &self.0.CreateTrueCondition().unwrap()) else { return Vec::new() };
            (0..found.Length().unwrap_or(0)).filter_map(|i| found.GetElement(i).ok()).filter_map(|e| Some((e.CurrentName().ok()?.to_string(), e))).collect()
        }
    }
    fn has(&self, name: &str) -> bool {
        self.all().iter().any(|e| e.0.contains(name))
    }
    fn see(&self, name: &str) {
        until(&format!("{name:?} is on show"), || self.has(name).then_some(()));
    }
    fn one(&self, name: &str) -> IUIAutomationElement {
        until(&format!("{name:?} can be found"), || self.all().into_iter().find(|e| e.0 == name).map(|e| e.1))
    }
    fn press(&self, name: &str) {
        let e = self.one(name);
        unsafe {
            if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                return p.Invoke().unwrap();
            }
            if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                return p.Toggle().unwrap();
            }
            e.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).unwrap().Select().unwrap();
        }
    }
}

/// Puts this thread on the hidden desktop.
fn hide() {
    let name: Vec<u16> = std::env::var("DEEPDIVE_NAMES").unwrap().encode_utf16().chain([0]).collect();
    unsafe {
        let desk = CreateDesktopW(name.as_ptr(), std::ptr::null(), std::ptr::null(), 0, 0x1000_01FF, std::ptr::null());
        assert!(desk != 0 && SetThreadDesktop(desk) != 0, "there is no hidden desktop, so nothing is shown");
    }
}

/// DeepDive's side, in the second process: the voice's answers come in line by line, and what is asked of it goes out.
#[test]
#[ignore]
fn interface() {
    if std::env::var("DEEPDIVE_NAMES").is_err() {
        return;
    }
    let shown = std::thread::spawn(|| {
        hide();
        let short = |n: &str| (n.len() < 5).then_some("Short names are often misheard");
        let send = |c| {
            if let Command::TryName { name } = c {
                println!("\n> {}", name.unwrap_or_default());
            }
        };
        let ui = Ui::new(&Config::load().unwrap(), Arc::new(send)).services(Services { can_wake: true, name_advice: Box::new(short), ..Default::default() });
        let p = ui.poster();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                match line.split_once(' ') {
                    Some(("yes", text)) => p.post(Event::NameHeard { text: text.into(), ok: true }),
                    Some((_, text)) => p.post(Event::NameHeard { text: text.into(), ok: false }),
                    None => p.menu(5),
                }
            }
            p.quit();
        });
        ui.run();
    });
    shown.join().unwrap();
}

struct Kill(Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill(); // only this test's own process
        let _ = self.0.wait();
    }
}

#[test]
#[ignore]
fn person() {
    if std::env::var("DEEPDIVE_NAMES").is_ok() {
        return;
    }
    let id = format!("deepdive-names-{}", std::process::id());
    let home = std::env::temp_dir().join(&id);
    std::env::set_var("DEEPDIVE_HOME", &home);
    std::env::set_var("DEEPDIVE_NAMES", &id);
    let mut config = Config { shortcut: "ctrl+alt+shift+f24".into(), ..Config::default() };
    config.voice.name = "qwen".into();
    config.save().unwrap();
    // A fresh thread: one that already has windows cannot change its desktop.
    std::thread::spawn(tries_a_name).join().unwrap();
    let _ = std::fs::remove_dir_all(home);
}

fn tries_a_name() {
    hide();
    let mut child = Run::new(std::env::current_exe().unwrap());
    child.args(["interface", "--exact", "--ignored", "--nocapture"]);
    let mut ui = Kill(child.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap());
    let (tx, asked) = mpsc::channel();
    let out = BufReader::new(ui.0.stdout.take().unwrap());
    std::thread::spawn(move || out.lines().map_while(Result::ok).filter_map(|l| l.strip_prefix("> ").map(String::from)).for_each(|l| drop(tx.send(l))));
    let input = RefCell::new(ui.0.stdin.take().unwrap());
    let tell = |s: &str| writeln!(input.borrow_mut(), "{s}").unwrap();
    let eyes: IUIAutomation = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap()
    };
    let window = || unsafe { FindWindowW(w!("DeepDiveSettings"), None) }.ok().filter(|h| !h.is_invalid());
    // The names it was asked to try since the last look; an empty one means to stop.
    let tried = || {
        std::thread::sleep(Duration::from_millis(200));
        asked.try_iter().collect::<Vec<String>>()
    };
    let saved = || Config::load().unwrap().voice;
    let heard = |text: &str, ok| tell(&format!("{} {text}", if ok { "yes" } else { "no" }));
    let open = || {
        until("the settings open", || {
            tell("open");
            std::thread::sleep(Duration::from_millis(200));
            window()
        })
    };
    let e = Eyes(eyes, open());
    e.press("Voice");
    e.see("Try it below; a longer name such as");

    // Trying, counting, and the end of it.
    e.press("Try the name");
    e.see("Say the name a few times. This ends by itself");
    assert_eq!(tried(), ["qwen"]);
    // There is room in sight for what will be heard.
    let (stop, mut all) = (e.one("Stop trying the name"), RECT::default());
    let room = unsafe {
        GetWindowRect(e.1, &mut all).unwrap();
        (all.bottom - stop.CurrentBoundingRectangle().unwrap().bottom) * 96 / windows::Win32::UI::HiDpi::GetDpiForWindow(e.1) as i32
    };
    assert!(room > 250, "only {room} pixels");
    heard("Qwen.", true);
    heard("Quinn", false);
    e.see("Heard \u{201c}Qwen\u{201d}: wakes");
    e.see("1 of 2 would wake it");
    e.press("Count Quinn too");
    e.see("Counts as the name now");
    assert_eq!(saved().sounds, ["quinn"]);
    assert_eq!(tried(), [""], "the voice begins anew, so the trying is over");
    e.see("2 of 2 would wake it");

    // It ends by itself, and what comes later is left out.
    e.press("Try the name again");
    assert_eq!(tried(), ["qwen"]);
    heard("", false);
    e.see("Nothing was heard");
    heard("Gwen", true);
    std::thread::sleep(Duration::from_millis(150));
    assert!(!e.has("Gwen"));
    assert!(tried().is_empty());

    // Stopped by hand, by another page and by closing.
    e.press("Try the name again");
    e.press("Stop trying the name");
    assert_eq!(tried(), ["qwen", ""]);
    e.press("Try the name again");
    e.press("Look");
    e.see("Hide when idle");
    assert_eq!(tried(), ["qwen", ""]);
    e.press("Brackets");
    e.press("Hide when idle");
    until("both are saved", || Some(Config::load().unwrap().look).filter(|l| l.mark == "brackets" && l.hide));
    e.press("History");
    e.press("Detailed logs");
    until("the logs are off", || (!Config::load().unwrap().detailed_logs).then_some(()));
    e.press("Voice");
    e.press("Send by itself");
    until("it is saved", || saved().send.then_some(()));

    // One taken back.
    e.press("Remove quinn");
    until("it is gone", || saved().sounds.is_empty().then_some(()));
    e.press("Try the name");
    heard("Quinn", false);
    e.press("Count Quinn too");
    until("it is back", || (saved().sounds == ["quinn"]).then_some(()));
    tried();

    // Another name begins without what the old one was mistaken for. It is used as typed, without Enter.
    let field = until("the field", || unsafe { FindWindowExW(e.1, None, w!("EDIT"), None) }.ok().filter(|h| !h.is_invalid()));
    unsafe {
        SendMessageW(field, WM_LBUTTONDOWN, WPARAM(1), LPARAM(0));
        SendMessageW(field, WM_LBUTTONUP, WPARAM(0), LPARAM(0));
        SendMessageW(field, WM_SETTEXT, WPARAM(0), LPARAM(w!("Jarvis").as_ptr() as isize));
    }
    assert_eq!(saved().name, "qwen");
    e.press("Try the name again");
    assert_eq!(tried(), ["Jarvis"]);
    assert!(saved().name == "Jarvis" && saved().sounds.is_empty());
    assert!(!e.has("Short names") && !e.has("Heard"));
    unsafe { PostMessageW(e.1, WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap() };
    until("the window closes", || window().is_none().then_some(()));
    assert_eq!(tried(), [""]);
    println!("trying, counting, removing, renaming, leaving and closing all work");
}
