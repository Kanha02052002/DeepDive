//! Checks the real windows: focus, shortcut, screen readers and settings. Left out of an ordinary `cargo test` because it
//! shows a small window of its own and uses the keyboard for a few seconds:
//!
//!     cargo test -p deepdive-ui --test live -- --ignored --nocapture
//!
//! The interface runs in a second process. A key is only ever sent after checking that one of the two test programs is in
//! front; otherwise the test stops. Whatever was in front before is put back.

use deepdive_types::{config::Config, *};
use deepdive_ui::{Checked, Hit, Offer, HitKind, Services, Ui, OWN_INPUT};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command as Run, Stdio};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::{Com::*, LibraryLoader::GetModuleHandleW, ProcessStatus::*, Threading::*};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const SHORTCUT: &str = "ctrl+alt+shift+f24";
const CLOUD: &str = "Send what is on the screen to models on the internet";

// ---- the interface, in the second process

#[test]
#[ignore]
fn interface() {
    if std::env::var("DEEPDIVE_LIVE").is_err() {
        return;
    }
    let config = Config { shortcut: SHORTCUT.into(), ..Config::default() };
    config.save().unwrap();
    let ui = Ui::new(&config, Arc::new(|c| println!("\n> {c:?}"))).services(Services {
        save_key: Box::new(|name, key| {
            println!("\n> key {name} {}", key == "made-up-1");
            Ok(())
        }),
        has_key: Box::new(|_| true),
        check: Box::new(|c, name| {
            let known = c.models.providers.get(name).is_some_and(|q| q.model == "gpt-mini" && q.key == "deepdive/openai");
            let r = if known { Ok(400) } else { Err("the test did not get what was typed".to_string()) };
            Checked { writes: r.clone(), picks: r }
        }),
        offered: Box::new(|_, _| Ok(["gpt-mini", "gpt-large"].map(|id| Offer { id: id.into(), free: false, writes: true }).to_vec())),
        suggest: Box::new(|typed, _, found| {
            if typed == "plan" {
                let one = |name: &str| Hit { kind: HitKind::File, name: name.into(), place: "Documents".into(), path: format!("C:\\{name}"), open: true };
                found(vec![one("Plan.pdf"), one("Plan old.pdf")]);
            }
        }),
        ..Default::default()
    });
    let p = ui.poster();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let line = line.unwrap();
            let (a, b) = line.split_once(' ').unwrap_or((&line, ""));
            match a {
                "menu" => p.menu(b.parse().unwrap()),
                "start" => p.post(Event::Started { job: b.parse().unwrap(), request: "Close it".into(), background: false, tag: String::new() }),
                "ask" => {
                    let (job, ask) = b.split_once(' ').unwrap();
                    p.post(Event::Ask { job: job.parse().unwrap(), ask: ask.parse().unwrap(), question: "Press \"Clear\" in Notepad?".into(), reason: "It cannot be undone.".into() });
                }
                "done" => p.post(Event::Finished { job: b.parse().unwrap(), ok: true, can_undo: 1 }),
                "point" => p.post(Event::Point { job: b.parse().unwrap(), rect: Rect { x: 500, y: 500, w: 120, h: 40 }, label: "Clear".into() }),
                "which" => {
                    let job = b.parse().unwrap();
                    p.post(Event::Started { job, request: "open studio".into(), background: false, tag: String::new() });
                    p.post(Event::Reply { job, text: "Which one do you mean: \"Studio One\" or \"Studio Two\"?".into(), last: true });
                    p.post(Event::Finished { job, ok: true, can_undo: 0 });
                }
                "heard" => p.post(Event::Heard { text: b.into(), confidence: 0.9 }),
                _ => {}
            }
        }
        p.quit();
    });
    ui.run();
    println!("\n> closed");
}

// ---- the person's side

struct Kill(Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill(); // only this test's own process
        let _ = self.0.wait();
    }
}

fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(4), "waited too long: {what}");
        wait(15);
    }
}

fn front() -> HWND {
    unsafe { GetForegroundWindow() }
}

fn owner(h: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

fn windows_of(pid: u32) -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        (*(l.0 as *mut Vec<HWND>)).push(h);
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
    }
    all.into_iter().filter(|h| owner(*h) == pid).collect()
}

fn style(h: HWND) -> WINDOW_EX_STYLE {
    WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32)
}

fn class(h: HWND) -> String {
    let mut b = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}

fn find(pid: u32, name: &str) -> Option<HWND> {
    windows_of(pid).into_iter().find(|h| class(*h) == name && unsafe { IsWindowVisible(*h) }.as_bool())
}

/// Presses and lets go of keys, but only while `at` is in front.
fn keys(at: HWND, list: &[(u16, bool)], unicode: bool, mark: usize) {
    assert_eq!(front(), at, "another window came to the front, so no key was sent");
    let all: Vec<INPUT> = list
        .iter()
        .map(|(k, down)| {
            let mut f = if *down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
            if unicode {
                f |= KEYEVENTF_UNICODE;
            }
            let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(if unicode { 0 } else { *k }), wScan: if unicode { *k } else { 0 }, dwFlags: f, time: 0, dwExtraInfo: mark };
            INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
        })
        .collect();
    assert_eq!(unsafe { SendInput(&all, size_of::<INPUT>() as i32) }, all.len() as u32);
}

fn tap(at: HWND, k: VIRTUAL_KEY) {
    keys(at, &[(k.0, true), (k.0, false)], false, 0);
}

fn with_control(at: HWND, k: u16) {
    keys(at, &[(VK_CONTROL.0, true), (k, true), (k, false), (VK_CONTROL.0, false)], false, 0);
}

fn write(at: HWND, s: &str) {
    let all: Vec<_> = s.encode_utf16().flat_map(|c| [(c, true), (c, false)]).collect();
    keys(at, &all, true, 0);
}

/// The shortcut, held until this goes away, so that no key stays down even when a check fails.
struct Chord;

impl Chord {
    const KEYS: [VIRTUAL_KEY; 4] = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_F24];
    fn hold(at: HWND) -> Self {
        assert_eq!(front(), at, "another window came to the front, so no key was sent");
        let c = Chord;
        keys(at, &Self::KEYS.map(|k| (k.0, true)), false, 0);
        c
    }
}

impl Drop for Chord {
    fn drop(&mut self) {
        let up = |k: VIRTUAL_KEY| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwFlags: KEYEVENTF_KEYUP, ..Default::default() } } };
        let mut all = Self::KEYS.map(up);
        all.reverse();
        unsafe { SendInput(&all, size_of::<INPUT>() as i32) };
    }
}

extern "system" fn plain(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, wp, l) }
}

/// A small window that stands in for the program the person is working in.
fn own_window() -> HWND {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || unsafe {
        let c = WNDCLASSW { lpfnWndProc: Some(plain), hInstance: GetModuleHandleW(None).unwrap().into(), lpszClassName: w!("DeepDiveLiveTest"), ..Default::default() };
        RegisterClassW(&c);
        let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
        let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("DeepDiveLiveTest"), w!("DeepDive test, closes by itself"), style, 200, 300, 460, 160, None, None, c.hInstance, None).unwrap();
        tx.send(h.0 as isize).unwrap();
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            DispatchMessageW(&m);
        }
    });
    HWND(rx.recv().unwrap() as _)
}

fn bring(h: HWND) {
    unsafe {
        let _ = SetForegroundWindow(h);
        if front() != h {
            // Restoring a minimised window of one's own is something Windows allows more often.
            let _ = ShowWindow(h, SW_MINIMIZE);
            wait(300);
            let _ = ShowWindow(h, SW_RESTORE);
            let _ = SetForegroundWindow(h);
            wait(300);
        }
    }
    println!("in front: {} (nothing: {})", class(front()), front().is_invalid());
    until("the test's own window comes to the front", || front() == h);
}

struct Eyes(IUIAutomation);

impl Eyes {
    fn all(&self, h: HWND) -> Vec<(String, i32, IUIAutomationElement)> {
        unsafe {
            let Ok(root) = self.0.ElementFromHandle(h) else { return Vec::new() };
            let Ok(found) = root.FindAll(TreeScope_Descendants, &self.0.CreateTrueCondition().unwrap()) else { return Vec::new() };
            (0..found.Length().unwrap_or(0))
                .filter_map(|i| {
                    let e = found.GetElement(i).ok()?;
                    Some((e.CurrentName().ok()?.to_string(), e.CurrentControlType().ok()?.0, e))
                })
                .collect()
        }
    }
    fn one(&self, h: HWND, name: &str) -> IUIAutomationElement {
        let mut hit = None;
        until(&format!("{name:?} can be found by a screen reader"), || {
            hit = self.all(h).into_iter().find(|e| e.0 == name).map(|e| e.2);
            hit.is_some()
        });
        hit.unwrap()
    }
    fn press(&self, h: HWND, name: &str) {
        let e = self.one(h, name);
        unsafe {
            if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                p.Invoke().unwrap_or_else(|e| panic!("{name:?} could not be pressed: {e}, there is now {:?}", self.all(h).into_iter().map(|e| e.0).collect::<Vec<_>>()));
            } else {
                e.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).unwrap().Toggle().unwrap();
            }
        }
    }
}

struct Said(mpsc::Receiver<String>);

impl Said {
    fn next(&self, what: &str) -> String {
        self.0.recv_timeout(Duration::from_secs(4)).unwrap_or_else(|_| panic!("nothing was sent: {what}"))
    }
    fn nothing(&self, ms: u64, what: &str) {
        if let Ok(s) = self.0.recv_timeout(Duration::from_millis(ms)) {
            panic!("{what}, but got {s}");
        }
    }
}

fn memory(pid: u32) -> f64 {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, false, pid).unwrap();
        let mut m = PROCESS_MEMORY_COUNTERS_EX2::default();
        GetProcessMemoryInfo(p, &mut m as *mut _ as *mut _, size_of_val(&m) as u32).unwrap();
        let _ = CloseHandle(p);
        m.PrivateWorkingSetSize as f64 / 1048576.0
    }
}

#[test]
#[ignore]
fn person() {
    let home = std::env::temp_dir().join(format!("deepdive-live-{}", std::process::id()));
    let before = front();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let eyes = Eyes(unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.unwrap());
    let own = own_window();
    bring(own);

    let mut child = Run::new(std::env::current_exe().unwrap());
    child.args(["interface", "--exact", "--ignored", "--nocapture"]).env("DEEPDIVE_LIVE", "1").env("DEEPDIVE_HOME", &home);
    let mut ui = Kill(child.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap());
    let pid = ui.0.id();
    let (tx, rx) = mpsc::channel();
    let out = BufReader::new(ui.0.stdout.take().unwrap());
    std::thread::spawn(move || {
        for l in out.lines().map_while(Result::ok) {
            if let Some(l) = l.strip_prefix("> ") {
                let _ = tx.send(l.to_string());
            }
        }
    });
    let said = Said(rx);
    let mut stdin = ui.0.stdin.take().unwrap();
    let mut tell = |s: &str| writeln!(stdin, "{s}").unwrap();

    // Starting takes nothing from the person, and nothing shows in Alt+Tab.
    until("the island appears", || find(pid, "DeepDiveIsland").is_some());
    let island = find(pid, "DeepDiveIsland").unwrap();
    wait(400);
    assert_eq!(front(), own, "starting took the keyboard");
    for h in windows_of(pid).into_iter().filter(|h| unsafe { IsWindowVisible(*h) }.as_bool()) {
        let ex = style(h);
        assert!(ex.contains(WS_EX_TOOLWINDOW) && !ex.contains(WS_EX_APPWINDOW), "{} would be in Alt+Tab", class(h));
    }
    println!("starts quietly, not in Alt+Tab");

    // A question takes its answer with its own number.
    tell("start 1");
    tell("ask 1 40");
    let go: IUIAutomationInvokePattern = unsafe { eyes.one(island, "Go ahead").GetCurrentPatternAs(UIA_InvokePatternId) }.unwrap();
    wait(600);
    assert_eq!(front(), own, "a question took the keyboard");
    let names: Vec<String> = eyes.all(island).into_iter().map(|e| e.0).collect();
    println!("a screen reader finds: {names:?}");
    assert!(names.iter().any(|n| n.contains("Clear") && n.contains("Notepad")), "the question is not readable");

    // The companion and the ring round the control let every click through and cannot be switched to.
    tell("point 1");
    let passive = || windows_of(pid).into_iter().filter(|h| class(*h) == "DeepDivePassive" && unsafe { IsWindowVisible(*h) }.as_bool()).collect::<Vec<_>>();
    until("the companion and its ring appear", || passive().len() == 5);
    for h in passive() {
        assert!(style(h).contains(WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW), "{:?}", style(h));
        let mut r = RECT::default();
        unsafe { GetWindowRect(h, &mut r).unwrap() };
        assert!((r.right - r.left) * (r.bottom - r.top) < 400 * 200, "a small window, not an overlay: {r:?}");
    }
    assert_eq!(front(), own, "pointing took the keyboard");
    println!("the companion lets clicks through");

    // It is replaced by another just as someone presses. The old button is dead, the new one does not work yet.
    // Finding the button can take longer than the wait itself on a busy computer, so this asks again until a press was early.
    let quick = unsafe { eyes.0.CreatePropertyCondition(UIA_NamePropertyId, &"Go ahead".into()).unwrap() };
    let root = unsafe { eyes.0.ElementFromHandle(island).unwrap() };
    let (mut go, mut refused, mut ask) = (go, 0, 60);
    while refused == 0 {
        ask += 1;
        assert!(ask < 80, "too slow here to press early, so this was not tested");
        let asked = Instant::now();
        tell(&format!("ask 1 {ask}"));
        wait(60); // on its way to the other process
        let old = unsafe { go.Invoke() }.expect_err("a press meant for the old question went through");
        assert_eq!(old.code().0 as u32, UIA_E_ELEMENTNOTAVAILABLE);
        go = unsafe { root.FindFirst(TreeScope_Children, &quick).and_then(|e| e.GetCurrentPatternAs(UIA_InvokePatternId)) }.unwrap();
        while asked.elapsed() < Duration::from_millis(350) {
            let Err(e) = (unsafe { go.Invoke() }) else {
                // The computer was busy and the press arrived late. That counts only after the full wait.
                assert!(asked.elapsed() >= Duration::from_millis(400), "a new question could be pressed after {:?}", asked.elapsed());
                assert_eq!(said.next("the late yes"), format!("Answer {{ ask: {ask}, yes: true }}"));
                refused = 0;
                break;
            };
            assert_eq!(e.code().0 as u32, UIA_E_ELEMENTNOTENABLED);
            refused += 1;
            wait(5);
        }
    }
    println!("{refused} early presses refused as not enabled yet");
    said.nothing(1, "the old question must not be answered by then");
    wait(250);
    unsafe { go.Invoke() }.unwrap();
    assert_eq!(said.next("yes"), format!("Answer {{ ask: {ask}, yes: true }}"));
    println!("a question waits, then takes its answer");

    // The same with the keyboard; DeepDive's own key presses do not count.
    tell("ask 1 42");
    eyes.one(island, "Go ahead");
    wait(600);
    tell("menu 1");
    until("the island has the keyboard", || front() == island);
    wait(100);
    keys(island, &[(VK_RETURN.0, true), (VK_RETURN.0, false)], false, OWN_INPUT);
    said.nothing(250, "DeepDive's own Enter must not answer");
    tap(island, VK_RETURN);
    assert_eq!(said.next("no"), "Answer { ask: 42, yes: false }"); // the keyboard starts on the careful choice
    until("the keyboard is given back after an answer", || front() == own);
    tell("ask 1 43");
    eyes.one(island, "Go ahead");
    wait(600);
    tell("menu 1");
    until("the island has the keyboard", || front() == island);
    wait(100);
    tap(island, VK_RIGHT);
    tap(island, VK_RETURN);
    assert_eq!(said.next("yes"), "Answer { ask: 43, yes: true }");
    until("the keyboard is given back after an answer", || front() == own);
    tell("done 1");
    println!("questions can be answered with the keyboard, not by DeepDive itself");

    // Typing, opened with a tap of the shortcut.
    let held = Chord::hold(own);
    wait(60);
    drop(held);
    until("a tap opens the box", || class(front()) == "DeepDiveBox");
    let host = front();
    assert!(style(host).contains(WS_EX_TOOLWINDOW), "the box would be in Alt+Tab");
    wait(250);
    // Ctrl+Backspace takes a word away and Ctrl+A chooses all, instead of writing squares.
    write(host, "open the caf\u{e9} lisst");
    with_control(host, VK_BACK.0);
    write(host, "list");
    wait(80);
    tap(host, VK_RETURN);
    let s = said.next("the request");
    tell("start 1");
    tell("done 1");
    eyes.press(island, "Close");
    assert!(s.starts_with("Run { request: \"open the caf\u{e9} list\", mode: Preview") && s.contains("from: Person") && s.contains(&format!("window: Some({})", own.0 as isize)), "{s}");
    until("the keyboard is given back after typing", || front() == own);
    let held = Chord::hold(own);
    wait(60);
    drop(held);
    until("a tap opens the box again", || class(front()) == "DeepDiveBox");
    wait(100);
    tap(front(), VK_ESCAPE);
    until("the keyboard is given back after Esc", || front() == own);
    println!("a tap opens the box, the keyboard goes back");

    // The send button sends like Enter, and has nothing to do while the box is empty.
    let held = Chord::hold(own);
    wait(60);
    drop(held);
    until("a tap opens the box for the button", || class(front()) == "DeepDiveBox");
    let host = front();
    wait(150);
    let send = eyes.one(island, "Send");
    assert!(!unsafe { send.CurrentIsEnabled() }.unwrap().as_bool(), "there is nothing to send yet");
    write(host, "open the garden plan");
    until("the button can be pressed", || unsafe { eyes.one(island, "Send").CurrentIsEnabled() }.unwrap().as_bool());
    eyes.press(island, "Send");
    let s = said.next("the request from the button");
    assert!(s.starts_with("Run { request: \"open the garden plan\", mode: Preview") && s.contains("from: Person"), "{s}");
    tell("start 1");
    tell("done 1");
    eyes.press(island, "Close");
    until("the keyboard is given back after the button", || front() == own);
    println!("the send button sends");

    // What is typed brings up files, which the arrow keys choose from.
    let held = Chord::hold(own);
    wait(60);
    drop(held);
    until("a tap opens the box for a file", || class(front()) == "DeepDiveBox");
    let host = front();
    wait(150);
    write(host, "plan");
    eyes.one(island, "Plan old.pdf, Documents, Open");
    tap(host, VK_DOWN);
    wait(80);
    tap(host, VK_RETURN);
    assert_eq!(said.next("the file"), r#"File { path: "C:\\Plan old.pdf", show: false, mode: Preview }"#);
    until("the keyboard is given back after a file", || front() == own);
    println!("a file can be picked from the list");

    // A question back is answered with a number, once the person has asked for the keyboard.
    tell("which 7");
    eyes.one(island, "Studio Two, App, 2");
    assert_eq!(front(), own, "a list took the keyboard");
    tell("menu 1");
    until("the island has the keyboard for the list", || front() == island);
    wait(100);
    tap(island, VK_2);
    let s = said.next("the choice");
    assert!(s.starts_with("App { name: \"Studio Two\""), "{s}");
    until("the keyboard is given back after choosing", || front() == own);
    tell("start 8"); // the app it chose opens
    tell("done 8");
    println!("a list is answered with a number");

    // Holding it talks, without taking the keyboard.
    let held = Chord::hold(own);
    let s = said.next("listening");
    let kept = front() == own;
    wait(200);
    drop(held);
    assert_eq!(s, "Listen { on: true }");
    assert!(kept, "talking took the keyboard");
    assert_eq!(said.next("not listening"), "Listen { on: false }");
    tell("heard "); // nothing was understood
    eyes.press(island, "Close");
    println!("holding it talks");

    // Settings.
    let rest = memory(pid);
    tell("menu 5");
    until("settings open", || find(pid, "DeepDiveSettings").is_some_and(|h| h == front()));
    let set = front();
    let load = || std::fs::read_to_string(home.join("config.toml")).unwrap_or_default();
    wait(300);
    println!("test build uses {rest:.2} MB, with settings open {:.2} MB", memory(pid));
    assert!(!load().contains("allow_cloud = true"));
    eyes.press(set, CLOUD);
    assert_eq!(said.next("settings changed"), "Reload");
    assert!(load().contains("allow_cloud = true"), "the switch was not saved");
    eyes.press(set, CLOUD);
    assert_eq!(said.next("settings changed"), "Reload");
    assert!(load().contains("allow_cloud = false"));
    // A key: typed, handed over, and nowhere afterwards.
    eyes.press(set, "Add a model");
    eyes.press(set, "OpenAI or similar");
    let edit = |name: &str| eyes.all(set).into_iter().find(|e| e.0 == name && e.1 == UIA_EditControlTypeId.0).map(|e| e.2);
    until("the fields are there, with their names", || edit("Key").is_some() && edit("Model").is_some());
    let field = edit("Key").unwrap();
    unsafe {
        assert!(field.CurrentIsPassword().unwrap().as_bool());
        field.SetFocus().unwrap();
    }
    wait(150);
    write(set, "made-up-1");
    wait(100);
    let shown = unsafe { field.GetCurrentPropertyValue(UIA_ValueValuePropertyId) }.map(|v| v.to_string()).unwrap_or_default();
    assert!(!shown.contains("made-up"), "the key can be read back");
    assert!(!load().contains("openai"), "nothing may be saved before it was tested");
    // A name longer than its box makes the box taller, while it is being typed, so that all of it can be read.
    const LONG: &str = "nvidia/nemotron-3.5-super-vl-120b-instruct-and-then-some-more-so-that-it-cannot-fit-in-one-line-of-the-box:free";
    let model = || edit("Model").expect("the model field has a name");
    let tall = || unsafe { model().CurrentBoundingRectangle() }.map(|r| r.bottom - r.top).unwrap();
    let one = tall();
    unsafe { model().SetFocus().unwrap() };
    wait(100);
    write(set, LONG);
    until("the box grows with a long name", || tall() >= one * 2);
    let value = || unsafe { model().GetCurrentPropertyValue(UIA_ValueValuePropertyId) }.map(|v| v.to_string()).unwrap();
    assert_eq!(value(), LONG);
    // From the first line to the last, all of them fit.
    let h = unsafe { model().CurrentNativeWindowHandle() }.unwrap();
    let ask = |m| unsafe { SendMessageW(h, m, WPARAM(0), LPARAM(0)) }.0 as i32;
    let (first, lines) = (ask(windows::Win32::UI::Controls::EM_GETFIRSTVISIBLELINE), ask(windows::Win32::UI::Controls::EM_GETLINECOUNT));
    assert!(first == 0 && lines >= 2 && tall() >= lines * one, "part of the name is out of sight: from line {first}, {lines} lines, {} px", tall());
    println!("a long name is shown whole, {one} px became {} px", tall());
    with_control(set, 0x41);
    tap(set, VK_BACK);
    until("the box shrinks again", || tall() == one);
    eyes.press(set, "gpt-mini");
    assert_eq!(said.next("the key"), "key deepdive/openai true");
    eyes.press(set, "Test and add");
    assert_eq!(said.next("a model was added"), "Reload");
    let text = load();
    assert!(text.contains("gpt-mini") && text.contains("plan = \"openai\""), "a tested model that writes is used at once");
    assert!(text.contains("deepdive/openai") && !text.contains("made-up"), "only the name belongs in the file");
    // The way out with the keyboard, which is also given back.
    unsafe { PostMessageW(set, WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap() };
    until("settings close", || find(pid, "DeepDiveSettings").is_none());
    println!("settings are saved, the key is handed over once");

    // A full-screen program is left alone, but a question still shows.
    bring(own);
    unsafe {
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let style = GetWindowLongPtrW(own, GWL_STYLE);
        SetWindowLongPtrW(own, GWL_STYLE, (WS_POPUP | WS_VISIBLE).0 as isize);
        let _ = SetWindowPos(own, None, 0, 0, w, h, SWP_NOZORDER | SWP_FRAMECHANGED);
        let shown = || IsWindowVisible(island).as_bool();
        let t = Instant::now();
        while shown() && t.elapsed() < Duration::from_millis(2500) {
            wait(15);
        }
        let hid = !shown();
        tell("start 2");
        tell("ask 2 50");
        wait(400);
        let asks = shown();
        tell("done 2");
        SetWindowLongPtrW(own, GWL_STYLE, style);
        let _ = SetWindowPos(own, None, 200, 300, 460, 160, SWP_NOZORDER | SWP_FRAMECHANGED);
        assert!(hid, "the island stayed over a full-screen window");
        assert!(asks, "a question has to show over a full-screen window");
    }
    println!("hides for a full-screen window, but not with a question");

    // The way out in the settings; the menus do the same.
    tell("menu 5");
    until("settings open for the way out", || find(pid, "DeepDiveSettings").is_some());
    let set = find(pid, "DeepDiveSettings").unwrap();
    until("the way out is there", || eyes.all(set).iter().any(|e| e.0 == "Stop DeepDive"));
    let quit = Instant::now();
    eyes.press(set, "Stop DeepDive");
    assert_eq!(said.next("quit"), "Quit");
    assert_eq!(said.next("closed"), "closed");
    println!("closes in {} ms", quit.elapsed().as_millis());
    drop(ui);
    unsafe {
        let _ = PostMessageW(own, WM_CLOSE, WPARAM(0), LPARAM(0));
        if !before.is_invalid() {
            let _ = SetForegroundWindow(before);
        }
    }
    let _ = std::fs::remove_dir_all(home);
}
