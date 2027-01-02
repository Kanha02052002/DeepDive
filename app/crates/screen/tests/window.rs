//! Drives a window made for the purpose (`examples/testwin.rs`), in the background, while the person keeps working.
//! What happened is read from what that window prints and from its controls, not from the code under test.
//!
//! The tests marked `ignored` bring a window to the front and use the real mouse and keyboard for a few seconds:
//!   cargo test -p deepdive-screen --test window -- --ignored --test-threads 1

use deepdive_screen::{watch_person, WindowsScreen};
use deepdive_types::*;
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc, Arc, Mutex, MutexGuard, OnceLock,
    },
    time::{Duration, Instant},
};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::*,
        System::{JobObjects::*, Threading::GetCurrentProcess},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

static ONE: Mutex<()> = Mutex::new(());
const GO: &dyn Fn() -> bool = &|| false;

/// Everything this test program starts ends with it, even after a crash.
fn tie_children() {
    static JOB: OnceLock<()> = OnceLock::new();
    JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(None, None).unwrap();
        let mut l = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        l.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, &l as *const _ as _, size_of_val(&l) as u32).unwrap();
        AssignProcessToJobObject(job, GetCurrentProcess()).unwrap();
    });
}

struct Win {
    child: Child,
    id: WindowId,
    lines: mpsc::Receiver<String>,
    /// The number that came with each real click and key, as the window received it.
    marks: std::cell::RefCell<Vec<String>>,
    front: HWND,
    may_front: bool,
    /// Set as soon as the window is seen in front, however briefly.
    seen_front: Arc<AtomicBool>,
    _one: MutexGuard<'static, ()>,
}

fn exe() -> std::path::PathBuf {
    let me = std::env::current_exe().unwrap();
    me.ancestors().map(|d| d.join("examples/testwin.exe")).find(|p| p.exists()).expect("build the examples first")
}

impl Win {
    fn open(args: &[&str]) -> Self {
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        tie_children();
        let front = unsafe { GetForegroundWindow() };
        let mut child = Command::new(exe()).args(args).stdout(Stdio::piped()).spawn().expect("build the examples first");
        let (tx, lines) = mpsc::channel();
        let out = BufReader::new(child.stdout.take().unwrap());
        std::thread::spawn(move || out.lines().map_while(Result::ok).for_each(|l| drop(tx.send(l))));
        let mut w = Self { child, id: 0, lines, marks: Default::default(), front, may_front: false, seen_front: Default::default(), _one: one };
        w.id = w.said("window ").trim().parse().unwrap();
        let (id, seen) = (w.id, Arc::downgrade(&w.seen_front));
        std::thread::spawn(move || {
            while let Some(s) = seen.upgrade() {
                if unsafe { GetForegroundWindow() } == HWND(id as _) {
                    s.store(true, Relaxed);
                }
                drop(s);
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        w
    }

    /// Waits for a line that starts with `what` and returns the rest.
    fn said(&self, what: &str) -> String {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let l = self.lines.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap_or_else(|_| panic!("the window never said {what:?}"));
            if let Some(m) = l.strip_prefix("mark ") {
                self.marks.borrow_mut().push(m.into());
            }
            if let Some(rest) = l.strip_prefix(what) {
                return rest.into();
            }
        }
    }

    fn silent(&self) -> Vec<String> {
        std::thread::sleep(Duration::from_millis(100));
        self.lines.try_iter().collect()
    }

    fn h(&self) -> HWND {
        HWND(self.id as _)
    }

    fn item(&self, id: i32) -> HWND {
        unsafe { GetDlgItem(self.h(), id).unwrap() }
    }

    fn text(&self, id: i32) -> String {
        let mut b = [0u16; 500];
        let n = unsafe { SendMessageW(self.item(id), WM_GETTEXT, WPARAM(500), LPARAM(b.as_mut_ptr() as isize)) }.0;
        String::from_utf16_lossy(&b[..n as usize])
    }

    fn set_text(&self, id: i32, t: &str) {
        let t = HSTRING::from(t);
        unsafe { SendMessageW(self.item(id), WM_SETTEXT, None, LPARAM(t.as_ptr() as isize)) };
    }

    /// Windows does not hand out the password itself, only its length.
    fn password_length(&self) -> isize {
        unsafe { SendMessageW(self.item(109), WM_GETTEXTLENGTH, None, None).0 }
    }

    fn checked(&self, id: i32) -> bool {
        unsafe { SendMessageW(self.item(id), BM_GETCHECK, None, None).0 == 1 }
    }
}

impl Drop for Win {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if self.may_front {
            unsafe { let _ = SetForegroundWindow(self.front); }
        } else if !std::thread::panicking() {
            assert!(!self.seen_front.load(Relaxed), "work in the background must never bring the window to the front");
        }
    }
}

fn find<'a>(s: &'a Snapshot, role: Role, name: &str) -> &'a Element {
    s.elements.iter().find(|e| e.role == role && e.name == name).unwrap_or_else(|| panic!("no {role:?} {name:?}"))
}

fn press(e: &Element) -> Action {
    Action::Press { element: e.clone() }
}

fn write(e: &Element, text: &str, append: bool) -> Action {
    Action::Type { element: Some(e.clone()), text: text.into(), append }
}

fn act(s: &mut WindowsScreen, w: &Win, a: Action) -> Result<Done, ScreenError> {
    s.act(w.id, &a, Way::Background)
}

fn physical(h: HWND) -> Rect {
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r).unwrap() };
    Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }
}

#[test]
fn reads_controls_and_keeps_contents_private() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    assert_eq!((a.window.app.as_str(), a.window.title.as_str(), a.window.pid), ("testwin", "DeepDive test window", w.child.id()));
    let save = find(&a, Role::Button, "Save");
    assert!(save.enabled && save.can.press && !save.in_dialog && !save.web && save.automation_id == "101");
    assert!(!find(&a, Role::Button, "Archive").enabled);
    assert_eq!(find(&a, Role::Checkbox, "Remember me").on, Some(false));
    assert_eq!(find(&a, Role::Radio, "Green").on, Some(true));
    let password = find(&a, Role::Field, "Password");
    assert!(password.password && !password.can.set_text && !password.filled);
    let name = find(&a, Role::Field, "Name");
    assert!(name.can.set_text && !name.password && !name.filled);
    assert!(find(&a, Role::Document, "Notes").filled);
    assert!(a.elements.iter().any(|e| e.role == Role::ListItem && e.name == "Item 1"));
    for (i, e) in a.elements.iter().enumerate() {
        assert_eq!(e.id as usize, i);
    }
    let all = format!("{a:?}");
    assert!(!all.contains("hunter2") && !all.contains("first line") && !all.contains("second line"));
    let b = s.snapshot(w.id).unwrap();
    assert_eq!(a.fingerprint, b.fingerprint, "a still window reads the same twice");
    w.set_text(107, "Ada");
    let c = s.snapshot(w.id).unwrap();
    assert!(find(&c, Role::Field, "Name").filled && !format!("{c:?}").contains("Ada"));
    assert_ne!(c.fingerprint, b.fingerprint);
}

#[test]
fn positions_are_real_pixels() {
    for args in [&[][..], &["--unaware"]] {
        let w = Win::open(args);
        let mut s = WindowsScreen::new().unwrap();
        let a = s.snapshot(w.id).unwrap();
        for (id, role, name) in [(101, Role::Button, "Save"), (107, Role::Field, "Name"), (115, Role::Button, "Open dialog")] {
            let (got, want) = (find(&a, role, name).rect, physical(w.item(id)));
            let off = [got.x - want.x, got.y - want.y, got.w - want.w, got.h - want.h];
            assert!(off.iter().all(|d| d.abs() <= 1), "{args:?} {name}: {got:?} is not {want:?}");
        }
    }
}

#[test]
fn presses_and_waits() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    let d = act(&mut s, &w, press(find(&a, Role::Button, "Save"))).unwrap();
    assert_eq!((d.way, d.undo), (Way::Background, None));
    assert_eq!(s.wait_ready(w.id, 3000, GO), Ready::Settled);
    assert_eq!(w.said("save "), "1");
    let b = s.snapshot(w.id).unwrap();
    find(&b, Role::Text, "Saved 1 times");
    assert_ne!(a.fingerprint, b.fingerprint);
    assert!(matches!(act(&mut s, &w, press(find(&b, Role::Button, "Archive"))), Err(ScreenError::Failed(_))));
    assert_eq!(w.silent(), Vec::<String>::new());
}

#[test]
fn a_switch_goes_back_unless_someone_changed_it() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    let undo = act(&mut s, &w, press(find(&a, Role::Checkbox, "Remember me"))).unwrap().undo.unwrap();
    assert!(w.checked(102));
    assert_eq!(w.said("check "), "true");
    s.undo(&undo, Way::Background).unwrap();
    assert!(!w.checked(102));
    assert!(matches!(s.undo(&undo, Way::Background), Err(ScreenError::Failed(_))), "it is already off");
    assert!(!w.checked(102));
}

#[test]
fn a_choice_goes_back() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    let undo = act(&mut s, &w, press(find(&a, Role::Radio, "Blue"))).unwrap().undo.unwrap();
    assert!(w.checked(105) && !w.checked(104));
    assert_eq!(w.said("radio "), "105");
    s.undo(&undo, Way::Background).unwrap();
    assert!(w.checked(104) && !w.checked(105));
    assert!(matches!(s.undo(&undo, Way::Background), Err(ScreenError::Failed(_))));

    let a = s.snapshot(w.id).unwrap();
    let item = |n: &str| Action::Click { element: find(&a, Role::ListItem, n).clone(), click: Click::Left };
    act(&mut s, &w, item("Item 2")).unwrap();
    let undo = act(&mut s, &w, item("Item 4")).unwrap().undo.unwrap();
    let chosen = || unsafe { SendMessageW(w.item(110), LB_GETCURSEL, None, None).0 };
    assert_eq!(chosen(), 3);
    s.undo(&undo, Way::Background).unwrap();
    assert_eq!(chosen(), 1);
}

#[test]
fn types_and_puts_text_back() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    let (name, notes) = (find(&a, Role::Field, "Name"), find(&a, Role::Document, "Notes"));
    let first = act(&mut s, &w, write(name, "Ada", false)).unwrap().undo.unwrap();
    w.said("name changed");
    let second = act(&mut s, &w, write(name, " Lovelace 😀", true)).unwrap().undo.unwrap();
    assert_eq!(w.text(107), "Ada Lovelace 😀");
    assert!(matches!(s.undo(&first, Way::Background), Err(ScreenError::Failed(_))), "not while the later change stands");
    s.undo(&second, Way::Background).unwrap();
    assert_eq!(w.text(107), "Ada");
    s.undo(&first, Way::Background).unwrap();
    assert_eq!(w.text(107), "");

    let undo = act(&mut s, &w, write(notes, "\nthird", true)).unwrap().undo.unwrap();
    assert_eq!(w.text(117), "first line\r\nsecond line\r\nthird");
    s.undo(&undo, Way::Background).unwrap();
    assert_eq!(w.text(117), "first line\r\nsecond line");
    let undo = act(&mut s, &w, write(notes, "new", false)).unwrap().undo.unwrap();
    w.set_text(117, "the person wrote this");
    assert!(matches!(s.undo(&undo, Way::Background), Err(ScreenError::Failed(_))));
    assert_eq!(w.text(117), "the person wrote this");
}

#[test]
fn never_types_into_passwords() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    let mut e = find(&a, Role::Field, "Password").clone();
    assert!(matches!(act(&mut s, &w, write(&e, "x", true)), Err(ScreenError::Refused(_))));
    // Even when the caller claims that it is an ordinary field.
    (e.password, e.can.set_text) = (false, true);
    for way in [Way::Background, Way::Front] {
        assert!(matches!(s.act(w.id, &write(&e, "x", false), way), Err(ScreenError::Refused(_))));
    }
    // And when the keyboard focus is there.
    let thread = unsafe { GetWindowThreadProcessId(w.h(), None) };
    unsafe {
        let me = windows::Win32::System::Threading::GetCurrentThreadId();
        assert!(windows::Win32::System::Threading::AttachThreadInput(me, thread, true).as_bool());
        let _ = SetFocus(w.item(109));
        let _ = windows::Win32::System::Threading::AttachThreadInput(me, thread, false);
    }
    let blind = Action::Type { element: None, text: "x".into(), append: true };
    let r = act(&mut s, &w, blind);
    assert!(matches!(r, Err(ScreenError::Refused(_))), "{r:?}");
    assert_eq!(w.password_length(), 7);
}

#[test]
fn anything_that_changed_is_stale() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    let save = find(&a, Role::Button, "Save").clone();
    w.set_text(101, "Delete all");
    assert_eq!(act(&mut s, &w, press(&save)), Err(ScreenError::Stale));
    w.set_text(101, "Save");
    unsafe { SetWindowPos(w.item(101), None, 10, 300, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE).unwrap() };
    assert_eq!(act(&mut s, &w, press(&save)), Err(ScreenError::Stale));
    unsafe { DestroyWindow(w.item(101)).unwrap_err() };
    let mut other = find(&a, Role::Button, "Hang").clone();
    other.id = save.id;
    assert_eq!(act(&mut s, &w, press(&other)), Err(ScreenError::Stale), "a number from another snapshot");
    other.id = 9999;
    assert_eq!(act(&mut s, &w, press(&other)), Err(ScreenError::Stale));
    assert_eq!(w.silent(), Vec::<String>::new());
}

#[test]
fn waits_for_slow_apps() {
    for (button, done, result) in [("Load with bar", "bar done", "Ready now"), ("Load quietly", "quiet done", "Quiet result")] {
        let w = Win::open(&["--delay-ms", "900"]);
        let mut s = WindowsScreen::new().unwrap();
        let a = s.snapshot(w.id).unwrap();
        let start = Instant::now();
        act(&mut s, &w, press(find(&a, Role::Button, button))).unwrap();
        assert_eq!(s.wait_ready(w.id, 8000, GO), Ready::Settled);
        let took = start.elapsed();
        w.said(done);
        find(&s.snapshot(w.id).unwrap(), Role::Button, result);
        assert!(took.as_millis() >= 880 && took.as_millis() < 2000, "{button}: {took:?}");
        // Too little time is reported and is not taken for ready.
        let a = s.snapshot(w.id).unwrap();
        act(&mut s, &w, press(find(&a, Role::Button, button))).unwrap();
        assert_eq!(s.wait_ready(w.id, 400, GO), Ready::StillChanging);
    }
}

#[test]
fn a_hanging_app_does_not_freeze_us() {
    let w = Win::open(&["--hang-ms", "3500"]);
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    let start = Instant::now();
    let pressed = act(&mut s, &w, press(find(&a, Role::Button, "Hang")));
    println!("pressing: {pressed:?} after {:?}", start.elapsed());
    assert!(matches!(pressed, Ok(_) | Err(ScreenError::Unknown(_))));
    assert_eq!(s.wait_ready(w.id, 300, GO), Ready::NotResponding);
    assert!(start.elapsed().as_millis() < 3200, "{:?}", start.elapsed());
    let t = Instant::now();
    assert!(matches!(s.snapshot(w.id), Err(ScreenError::Failed(_))));
    assert!(t.elapsed().as_millis() < 1500, "{:?}", t.elapsed());
    assert_eq!(s.wait_ready(w.id, 8000, GO), Ready::Settled, "the full limit is there for slow apps");
    w.said("awake");
}

#[test]
fn a_dialog_is_read_first_and_blocks_what_is_behind() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    let start = Instant::now();
    act(&mut s, &w, press(find(&a, Role::Button, "Open dialog"))).unwrap();
    println!("pressed after {:?}", start.elapsed());
    assert_eq!(s.wait_ready(w.id, 4000, GO), Ready::Settled);
    println!("dialog ready after {:?}", start.elapsed());
    w.said("dialog open");
    let b = s.snapshot(w.id).unwrap();
    let no = find(&b, Role::Button, "No");
    assert!(no.in_dialog && no.enabled && no.id < find(&b, Role::Button, "Save").id);
    assert!(!find(&b, Role::Button, "Save").enabled && !find(&b, Role::Button, "Save").in_dialog);
    assert_eq!(act(&mut s, &w, press(find(&b, Role::Button, "Save"))), Err(ScreenError::Blocked));
    act(&mut s, &w, press(no)).unwrap();
    assert_eq!(w.said("dialog "), "7");
    assert_eq!(s.wait_ready(w.id, 3000, GO), Ready::Settled);
}

#[test]
fn clocks_settle_videos_do_not_and_stopping_is_quick() {
    let w = Win::open(&["--clock"]);
    let mut s = WindowsScreen::new().unwrap();
    s.snapshot(w.id).unwrap();
    assert_eq!(s.wait_ready(w.id, 4000, GO), Ready::Settled);
    drop(w);
    let w = Win::open(&["--video"]);
    let start = Instant::now();
    assert_eq!(s.wait_ready(w.id, 900, GO), Ready::StillChanging);
    assert!(start.elapsed().as_millis() < 1300, "{:?}", start.elapsed());
    let start = Instant::now();
    assert_eq!(s.wait_ready(w.id, 9000, &|| start.elapsed().as_millis() > 200), Ready::Stopped);
    assert!(start.elapsed().as_millis() < 500, "{:?}", start.elapsed());
}

#[test]
fn a_closed_window_is_closed() {
    let mut w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    w.child.kill().unwrap();
    w.child.wait().unwrap();
    assert_eq!(s.wait_ready(w.id, 3000, GO), Ready::Closed);
    assert_eq!(s.snapshot(w.id), Err(ScreenError::Closed));
    assert_eq!(act(&mut s, &w, press(find(&a, Role::Button, "Save"))), Err(ScreenError::Closed));
}

#[test]
fn says_when_the_front_is_needed() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    let e = find(&a, Role::ListItem, "Item 1").clone();
    for x in [
        Action::Keys { keys: "ctrl+a".into() },
        Action::Click { element: e.clone(), click: Click::Right },
        Action::Click { element: e.clone(), click: Click::Double },
        Action::Drag { from: e.clone(), to: find(&a, Role::ListItem, "Item 3").clone() },
        Action::Activate { window: w.id },
        press(find(&a, Role::Text, "Size")),
    ] {
        assert_eq!(act(&mut s, &w, x), Err(ScreenError::NeedsFront));
    }
    assert!(matches!(act(&mut s, &w, Action::Keys { keys: "nonsense".into() }), Err(ScreenError::Failed(_))));
    assert_eq!(w.silent(), Vec::<String>::new());
}

#[test]
fn undo_says_when_the_front_is_needed() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    for u in [Undo::Activate { window: w.id }, Undo::Keys { window: w.id, keys: "ctrl+z".into() }] {
        assert_eq!(s.undo(&u, Way::Background), Err(ScreenError::NeedsFront));
    }
}

#[test]
fn reads_fields_and_labels_but_not_passwords() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    w.set_text(107, "Ada");
    let a = s.snapshot(w.id).unwrap();
    let mut read = |r, n| s.read(w.id, find(&a, r, n));
    assert_eq!(read(Role::Field, "Name").unwrap(), "Ada");
    assert_eq!(read(Role::Document, "Notes").unwrap(), "first line\r\nsecond line");
    assert_eq!(read(Role::Dropdown, "Size").unwrap(), "Small");
    assert_eq!(read(Role::Text, "Not saved").unwrap(), "Not saved");
    assert_eq!(read(Role::Button, "Archive").unwrap(), "Archive", "reading works on what is switched off");
    assert!(matches!(read(Role::Field, "Password"), Err(ScreenError::Refused(_))));
    let mut lie = find(&a, Role::Field, "Password").clone();
    lie.password = false;
    assert!(matches!(s.read(w.id, &lie), Err(ScreenError::Refused(_))));
    w.set_text(120, "Saved");
    assert_eq!(s.read(w.id, find(&a, Role::Text, "Not saved")), Err(ScreenError::Stale));
}

#[test]
fn sleeps_until_something_changes() {
    let mut w = Win::open(&["--delay-ms", "600"]);
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    while s.wait_change(w.id, 300, GO) {}
    let start = Instant::now();
    let before = own_cpu();
    assert!(!s.wait_change(w.id, 3000, GO), "nothing happened");
    let used = own_cpu() - before;
    println!("cpu time while watching for 3 s: {used:?}");
    assert!((2950..3300).contains(&start.elapsed().as_millis()) && used.as_millis() <= 31);
    let start = Instant::now();
    assert!(!s.wait_change(w.id, 9000, &|| start.elapsed().as_millis() > 150));
    assert!(start.elapsed().as_millis() < 260, "{:?}", start.elapsed());

    // Something that happens on its own a little later.
    let button = w.item(112).0 as isize;
    let later = |ms, m| {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(ms));
            unsafe { let _ = PostMessageW(HWND(button as _), m, None, None); }
            Instant::now()
        })
    };
    let t = later(300, BM_CLICK);
    assert!(s.wait_change(w.id, 5000, GO));
    println!("noticed {:?} after the change", t.join().unwrap().elapsed());
    w.said("bar done");
    // A change while the window is being read is reported by the next call.
    while s.wait_change(w.id, 200, GO) {}
    w.set_text(119, "changed in between");
    std::thread::sleep(Duration::from_millis(100));
    s.snapshot(w.id).unwrap();
    assert!(s.wait_change(w.id, 0, GO));
    // Watching must not get in the way of acting.
    s.act(w.id, &press(find(&a, Role::Button, "Save")), Way::Background).unwrap();
    assert_eq!(s.wait_ready(w.id, 3000, GO), Ready::Settled);

    while s.wait_change(w.id, 200, GO) {}
    let mut child = std::mem::replace(&mut w.child, Command::new("cmd").args(["/c", "exit"]).spawn().unwrap());
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        child.kill().unwrap();
        child.wait().unwrap();
    });
    assert!(s.wait_change(w.id, 5000, GO), "closing is a change");
    t.join().unwrap();
    assert!(s.wait_change(w.id, 5000, GO));
}

fn own_cpu() -> Duration {
    let (mut a, mut b, mut k, mut u) = Default::default();
    unsafe { windows::Win32::System::Threading::GetThreadTimes(windows::Win32::System::Threading::GetCurrentThread(), &mut a, &mut b, &mut k, &mut u).unwrap() };
    let n = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) * 100;
    Duration::from_nanos(n(k) + n(u))
}

#[test]
fn every_kind_of_text_change_is_noticed() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    for (id, what) in [(119, "label"), (101, "button"), (107, "field"), (117, "document"), (0, "title")] {
        while s.wait_change(w.id, 300, GO) {}
        let start = Instant::now();
        if id == 0 { unsafe { SetWindowTextW(w.h(), windows::core::w!("Other")).unwrap() } } else { w.set_text(id, "new") }
        assert!(s.wait_change(w.id, 2500, GO), "{what}");
        println!("{what}: noticed after {:?}", start.elapsed());
    }
}

#[test]
fn never_uses_its_own_windows() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    // A window of this very process, hidden, standing in for the island and its "Go ahead" button.
    let own = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("BUTTON"), windows::core::w!("Go ahead"), WS_POPUP, 0, 0, 90, 30, None, None, None, None) }.unwrap();
    let id = own.0 as WindowId;
    let e = find(&a, Role::Button, "Save").clone();
    let refused = |r: Result<(), ScreenError>| assert!(matches!(r, Err(ScreenError::Refused(_))), "{r:?}");
    let click = |click| Action::Click { element: e.clone(), click };
    for way in [Way::Background, Way::Front] {
        for x in [
            press(&e), click(Click::Left), click(Click::Right), click(Click::Double), write(&e, "x", false),
            Action::Type { element: None, text: "x".into(), append: true }, Action::Keys { keys: "enter".into() },
            Action::Scroll { element: None, notches: 1 }, Action::Scroll { element: Some(e.clone()), notches: 1 },
            Action::Drag { from: e.clone(), to: e.clone() }, Action::Activate { window: id },
        ] {
            refused(s.act(id, &x, way).map(drop));
        }
        // Coming forward is refused as well when the action itself names another window.
        refused(s.act(w.id, &Action::Activate { window: id }, way).map(drop));
        let t = Target { window: id, app: String::new(), role: Role::Button, name: "Go ahead".into(), automation_id: String::new() };
        for u in [
            Undo::Text { target: t.clone(), before: "a".into(), after: "b".into() }, Undo::Toggle { target: t.clone(), was_on: true },
            Undo::Select { target: t, before: "a".into() }, Undo::Close { window: id, app: "deepdive".into() },
            Undo::Activate { window: id }, Undo::Keys { window: id, keys: "ctrl+z".into() },
        ] {
            refused(s.undo(&u, way));
        }
    }
    refused(s.read(id, &e).map(drop));
    refused(s.snapshot(id).map(drop));
    unsafe { DestroyWindow(own).unwrap() };
    assert_eq!(w.silent(), Vec::<String>::new());
}

#[test]
#[ignore = "takes the front window for a second and puts a small window of its own over the test window"]
fn a_real_click_never_lands_on_what_covers_the_control() {
    let mut w = Win::open(&[]);
    w.may_front = true;
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    let item = find(&a, Role::ListItem, "Item 2");
    s.act(w.id, &Action::Activate { window: w.id }, Way::Front).unwrap();
    let r = item.rect;
    let own = unsafe { CreateWindowExW(WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, windows::core::w!("BUTTON"), windows::core::w!("Go ahead"), WS_POPUP | WS_VISIBLE, r.x - 5, r.y - 5, r.w + 10, r.h + 10, None, None, None, None) }.unwrap();
    let covered = [Click::Right, Click::Double].map(|click| s.act(w.id, &Action::Click { element: item.clone(), click }, Way::Front));
    let drag = s.act(w.id, &Action::Drag { from: item.clone(), to: find(&a, Role::ListItem, "Item 5").clone() }, Way::Front);
    unsafe { DestroyWindow(own).unwrap() };
    assert!(covered.iter().chain([&drag]).all(|r| matches!(r, Err(ScreenError::Failed(_)))), "{covered:?} {drag:?}");
    assert_eq!(w.silent(), Vec::<String>::new());
    s.act(w.id, &Action::Click { element: item.clone(), click: Click::Right }, Way::Front).unwrap();
    w.said("right ");
}

#[test]
fn scrolls_in_the_background() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    let top = || unsafe { SendMessageW(w.item(110), LB_GETTOPINDEX, None, None).0 };
    act(&mut s, &w, Action::Scroll { element: Some(find(&a, Role::ListItem, "Item 2").clone()), notches: 2 }).unwrap();
    assert_eq!(top(), 6);
    act(&mut s, &w, Action::Scroll { element: None, notches: -1 }).unwrap();
    assert_eq!(top(), 3);
    act(&mut s, &w, Action::Scroll { element: None, notches: -40 }).unwrap();
    assert_eq!(top(), 0);
}

#[test]
fn a_minimised_window_still_works() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    unsafe { let _ = ShowWindow(w.h(), SW_SHOWMINNOACTIVE); }
    let a = s.snapshot(w.id).unwrap();
    act(&mut s, &w, press(find(&a, Role::Button, "Save"))).unwrap();
    assert_eq!(w.said("save "), "1");
    act(&mut s, &w, write(find(&a, Role::Field, "Name"), "Ada", false)).unwrap();
    assert_eq!(w.text(107), "Ada");
    assert!(unsafe { IsIconic(w.h()) }.as_bool());
}

#[test]
fn finds_a_new_window_and_closes_only_its_own() {
    let old = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    let before: Vec<WindowId> = s.windows().iter().map(|w| w.id).collect();
    assert!(before.contains(&old.id));
    let start = Instant::now();
    assert_eq!(s.wait_window(&before, "testwin", 300, GO), None, "the old window is not a new one");
    assert!((280..700).contains(&start.elapsed().as_millis()));

    let mut child = Command::new(exe()).stdout(Stdio::null()).spawn().unwrap();
    let start = Instant::now();
    let new = s.wait_window(&before, "testwin", 5000, GO).unwrap();
    println!("new window after {:?}", start.elapsed());
    assert_eq!((new.pid, new.app.as_str()), (child.id(), "testwin"));
    assert_eq!(s.wait_ready(new.id, 5000, GO), Ready::Settled);
    let close = |w: WindowId, app: &str| Undo::Close { window: w, app: app.into() };
    assert!(matches!(s.undo(&close(old.id, "testwin"), Way::Background), Err(ScreenError::Failed(_))), "DeepDive did not open this one");
    assert!(matches!(s.undo(&close(new.id, "notepad"), Way::Background), Err(ScreenError::Failed(_))));
    s.undo(&close(new.id, "testwin"), Way::Background).unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
#[ignore = "takes the front window for a second"]
fn an_older_window_that_comes_forward_ends_the_wait() {
    let mut w = Win::open(&[]);
    w.may_front = true;
    let mut s = WindowsScreen::new().unwrap();
    let before: Vec<WindowId> = s.windows().iter().map(|w| w.id).collect();
    let id = w.id;
    unsafe { let _ = ShowWindow(w.h(), SW_SHOWMINNOACTIVE); }
    // Something else brings it up while the wait goes on, as a program does that was running already.
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        WindowsScreen::new().unwrap().act(id, &Action::Activate { window: id }, Way::Front).unwrap();
    });
    let start = Instant::now();
    assert_eq!(s.wait_window(&before, "testwin", 8000, GO), None, "it is not a new window");
    let took = start.elapsed().as_millis();
    other.join().unwrap();
    println!("the wait ended after {took} ms");
    assert!((600..3000).contains(&took), "{took} ms");
    assert_eq!(s.front().map(|w| w.id), Some(id));
}

#[test]
fn several_workers_at_once() {
    for _ in 0..20 {
        let all: Vec<_> = (0..4).map(|_| std::thread::spawn(|| WindowsScreen::new().map(|mut s| s.windows().len()))).collect();
        all.into_iter().for_each(|t| assert!(t.join().unwrap().is_ok()));
    }
}

#[test]
fn does_not_list_itself() {
    let mut s = WindowsScreen::new().unwrap();
    assert!(s.windows().iter().all(|w| w.pid != std::process::id() && !w.title.is_empty()));
    assert!(s.front().is_none_or(|w| w.pid != std::process::id()));
}

#[test]
fn lists_start_menu_apps_and_starts_nothing_unknown() {
    let mut s = WindowsScreen::new().unwrap();
    let start = Instant::now();
    let all = s.apps();
    println!("{} apps in {:?}", all.len(), start.elapsed());
    assert!(all.iter().any(|a| a == "Calculator"));
    assert!(matches!(s.act(0, &Action::Launch { app: "C:\\Windows\\regedit.exe".into() }, Way::Background), Err(ScreenError::Failed(_))));
}

fn median(what: &str, mut each: impl FnMut() -> Duration) -> f64 {
    let mut v: Vec<f64> = (0..10).map(|_| each().as_secs_f64() * 1000.).collect();
    v.sort_by(f64::total_cmp);
    println!("{what}: median {:.0} ms, slowest {:.0} ms", v[5], v[9]);
    v[5]
}

#[test]
fn timings() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    let time = |f: &mut dyn FnMut()| {
        let t = Instant::now();
        f();
        t.elapsed()
    };
    median("snapshot", || time(&mut || drop(s.snapshot(w.id).unwrap())));
    let mut waits = Vec::new();
    median("press", || {
        let a = s.snapshot(w.id).unwrap();
        let e = find(&a, Role::Button, "Save").clone();
        let d = time(&mut || drop(act(&mut s, &w, press(&e)).unwrap()));
        waits.push(time(&mut || assert_eq!(s.wait_ready(w.id, 5000, GO), Ready::Settled)));
        d
    });
    let ready = median("ready after a press", || waits.pop().unwrap());
    median("type", || {
        let a = s.snapshot(w.id).unwrap();
        let e = find(&a, Role::Field, "Name").clone();
        time(&mut || drop(act(&mut s, &w, write(&e, "x", true)).unwrap()))
    });
    median("windows", || time(&mut || drop(s.windows())));
    assert!(ready < 200., "a fast app must not be kept waiting: {ready}");
}

// ---- With the real mouse and keyboard, for a few seconds ----

#[test]
#[ignore = "takes the front window and the real mouse and keyboard for about three seconds"]
fn front_input() {
    let mut w = Win::open(&[]);
    w.may_front = true;
    let mut s = WindowsScreen::new().unwrap();
    let act = |s: &mut WindowsScreen, a: Action| s.act(w.id, &a, Way::Front);
    let a = s.snapshot(w.id).unwrap();
    let e = |n: &str| find(&a, Role::ListItem, n).clone();
    let inside = |p: String, r: Rect| {
        let v: Vec<i32> = p.split(' ').map(|n| n.parse().unwrap()).collect();
        assert!(v[0] >= r.x && v[0] < r.x + r.w && v[1] >= r.y && v[1] < r.y + r.h, "{p} is not in {r:?}");
    };
    let d = act(&mut s, Action::Click { element: e("Item 2"), click: Click::Right }).unwrap();
    assert_eq!((d.way, d.undo), (Way::Front, None));
    inside(w.said("right "), e("Item 2").rect);
    act(&mut s, Action::Click { element: e("Item 3"), click: Click::Double }).unwrap();
    inside(w.said("double "), e("Item 3").rect);
    w.said("list double");
    act(&mut s, Action::Drag { from: e("Item 1"), to: e("Item 4") }).unwrap();
    inside(w.said("down "), e("Item 1").rect);
    inside(w.said("up "), e("Item 4").rect);

    // A click on the field puts the caret there; then the keyboard types where the focus is.
    let name = find(&a, Role::Field, "Name");
    act(&mut s, press(name)).unwrap();
    inside(w.said("down "), name.rect);
    act(&mut s, Action::Keys { keys: "shift+a".into() }).unwrap();
    act(&mut s, Action::Type { element: None, text: "da é😀".into(), append: true }).unwrap();
    assert_eq!(w.text(107), "Ada é😀");
    act(&mut s, press(find(&a, Role::Field, "Password"))).unwrap();
    for keys in ["a", "ctrl+v"] {
        assert!(matches!(act(&mut s, Action::Keys { keys: keys.into() }), Err(ScreenError::Refused(_))));
    }
    assert_eq!(w.password_length(), 7);
    let mut marks = w.marks.take();
    marks.extend(w.silent().iter().filter_map(|l| l.strip_prefix("mark ").map(String::from)));
    println!("{} real clicks and keys arrived", marks.len());
    assert!(marks.len() >= 8 && marks.iter().all(|m| *m == OWN_INPUT.to_string()), "{marks:?}");
    for k in [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LBUTTON, VK_RBUTTON] {
        assert!(unsafe { GetAsyncKeyState(k.0 as i32) } >= 0, "{k:?} was left held down");
    }
}

#[test]
#[ignore = "opens a window that comes to the front by itself for a moment"]
fn a_new_app_that_comes_forward_by_itself_is_sent_back() {
    let mut w = Win::open(&["--fresh"]);
    w.may_front = true;
    let mut s = WindowsScreen::new().unwrap();
    let a = s.snapshot(w.id).unwrap();
    let d = act(&mut s, &w, press(find(&a, Role::Button, "Save"))).unwrap();
    s.wait_ready(w.id, 3000, GO);
    let (took, still) = (w.seen_front.load(Relaxed), unsafe { GetForegroundWindow() } == w.h());
    println!("came forward: {took}, still in front afterwards: {still}, reported as {:?}", d.way);
    assert!(!still);
}

/// Closes the Calculator that a test opened, also when the test fails.
struct Closing(WindowId);
impl Drop for Closing {
    fn drop(&mut self) {
        let _ = unsafe { PostMessageW(HWND(self.0 as _), WM_CLOSE, None, None) };
    }
}

#[test]
#[ignore = "starts Calculator, which comes to the front, and closes it again"]
fn calculator() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let was = unsafe { GetForegroundWindow() };
    let mut s = WindowsScreen::new().unwrap();
    s.apps();
    let before: Vec<WindowId> = s.windows().iter().map(|w| w.id).collect();
    let start = Instant::now();
    s.act(0, &Action::Launch { app: "calculator".into() }, Way::Background).unwrap();
    let w = s.wait_window(&before, "Calculator", 15000, GO).expect("Calculator did not open");
    let window = start.elapsed();
    assert_eq!(s.wait_ready(w.id, 15000, GO), Ready::Settled);
    let _close = Closing(w.id);
    println!("{w:?}: window after {window:?}, ready after {:?}", start.elapsed());
    unsafe { let _ = SetForegroundWindow(was); }
    let a = s.snapshot(w.id).unwrap();
    println!("{} controls in {} ms", a.elements.len(), a.took_ms);
    let mut waits = Vec::new();
    for n in ["Five", "Plus", "Three", "Equals"] {
        let a = s.snapshot(w.id).unwrap();
        s.act(w.id, &press(find(&a, Role::Button, n)), Way::Background).unwrap();
        let t = Instant::now();
        assert_eq!(s.wait_ready(w.id, 5000, GO), Ready::Settled);
        waits.push(t.elapsed());
    }
    let mut v: Vec<u32> = (0..10).map(|_| s.snapshot(w.id).unwrap().took_ms).collect();
    v.sort();
    println!("snapshot: median {} ms, slowest {} ms", v[5], v[9]);
    let a = s.snapshot(w.id).unwrap();
    let shown = a.elements.iter().find(|e| e.automation_id == "CalculatorResults").map(|e| e.name.clone());
    for n in ["One", "Two", "Four", "Six", "Seven", "Nine"] {
        let a = s.snapshot(w.id).unwrap();
        s.act(w.id, &press(find(&a, Role::Button, n)), Way::Background).unwrap();
        let t = Instant::now();
        assert_eq!(s.wait_ready(w.id, 5000, GO), Ready::Settled);
        waits.push(t.elapsed());
    }
    waits.sort();
    println!("ready after a press: median {:?}, slowest {:?}", waits[5], waits[9]);
    unsafe { let _ = ShowWindow(HWND(w.id as _), SW_SHOWMINNOACTIVE); }
    std::thread::sleep(Duration::from_millis(500));
    println!("minimised: {:?}", s.windows().iter().find(|x| x.id == w.id));
    s.undo(&Undo::Close { window: w.id, app: w.app.clone() }, Way::Background).unwrap();
    assert_eq!(w.app, "CalculatorApp");
    assert_eq!(shown.as_deref(), Some("Display is 8"));
}

#[test]
#[ignore = "installs input hooks for a moment and moves the real mouse by one pixel and back"]
fn hooks_ignore_injected_input() {
    let (tx, rx) = mpsc::channel();
    let watch = watch_person(Box::new(move |t| tx.send(t).unwrap_or(())));
    watch.foreground(true);
    let nudge = |dx| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dwFlags: MOUSEEVENTF_MOVE, ..Default::default() } } };
    // F24 is on no ordinary keyboard and does nothing.
    let key = |f| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_F24, dwFlags: f, ..Default::default() } } };
    let n = unsafe { SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP), nudge(1), nudge(-1)], size_of::<INPUT>() as i32) };
    assert_eq!(n, 4);
    let told = rx.recv_timeout(Duration::from_millis(300));
    println!("told: {told:?} (anything here was the person)");
    let t = Instant::now();
    drop(watch);
    assert!(t.elapsed().as_millis() < 300, "the hooks go away with the watch");
    assert!(told.is_err());
}

#[test]
fn a_picture_of_one_window_and_never_of_a_password() {
    let w = Win::open(&[]);
    let mut s = WindowsScreen::new().unwrap();
    assert!(matches!(s.picture(w.id), Err(ScreenError::Refused(why)) if why.contains("password")));
    // Hidden, it is not on show any more. The window stays where it is, behind everything else.
    unsafe { let _ = ShowWindow(w.item(109), SW_HIDE); }
    let jpeg = s.picture(w.id).unwrap();
    assert!(jpeg.starts_with("/9j/") && jpeg.len() > 4000, "{} letters", jpeg.len());
    // To look at it by hand.
    if let Ok(to) = std::env::var("PICTURE_OUT") {
        std::fs::write(to, jpeg).unwrap();
    }
    assert_eq!(s.picture(0x7fff_1234), Err(ScreenError::Closed));
}

/// One part of a window that gives errors must not hide the others, nor what is in it.
#[test]
fn a_part_that_gives_errors_does_not_spoil_the_rest() {
    for how in ["0", "1", "2", "3", "4", "5"] {
        let w = Win::open(&["--broken", how]);
        let mut s = WindowsScreen::new().unwrap();
        let t = Instant::now();
        let a = s.snapshot(w.id);
        let took = t.elapsed();
        let names: Vec<String> = a.as_ref().map(|a| a.elements.iter().filter(|e| ["First chat", "Send now", "Inside", "Deeper", "Save"].contains(&e.name.as_str())).map(|e| e.name.clone()).collect()).unwrap_or_default();
        println!("{how}: {:?} after {took:?}, {names:?}", a.as_ref().map(|a| a.elements.len()));
        let a = a.unwrap();
        assert!(names.contains(&"Save".into()) && names.contains(&"First chat".into()) && took < Duration::from_millis(2000), "{how}: {names:?} {took:?}");
        act(&mut s, &w, press(find(&a, Role::Button, "First chat"))).unwrap();
        assert_eq!(w.said("invoked "), "First chat");
        assert!(matches!(s.wait_ready(w.id, 3000, GO), Ready::Settled | Ready::StillChanging));
    }
}

/// Reading part by part finds the same as asking for everything at once.
#[test]
fn in_parts_it_is_the_same_window() {
    let w = Win::open(&["--broken", "0"]);
    let (mut whole, mut parts) = (WindowsScreen::new().unwrap(), WindowsScreen::new().unwrap());
    parts.only_in_parts();
    let list = |s: &Snapshot| { let mut l: Vec<String> = s.elements.iter().map(|e| format!("{:?} {} {:?} {:?} {}", e.role, e.name, e.rect, e.can, e.password)).collect(); l.sort(); l };
    let t = Instant::now();
    let b = parts.snapshot(w.id).unwrap();
    println!("in parts: {} controls in {:?}", b.elements.len(), t.elapsed());
    assert_eq!(list(&whole.snapshot(w.id).unwrap()), list(&b));
    act(&mut parts, &w, press(find(&b, Role::Button, "Deeper"))).unwrap();
    assert_eq!(w.said("invoked "), "Deeper");
    assert_eq!(parts.wait_ready(w.id, 3000, GO), Ready::Settled);
}

/// A place from a picture is pressed with the real mouse.
#[test]
#[ignore = "brings a window to the front"]
fn a_place_in_a_picture_is_pressed() {
    let mut w = Win::open(&["--fresh"]);
    w.may_front = true;
    let mut s = WindowsScreen::new().unwrap();
    let save = physical(w.item(101)).centre();
    let all = physical(w.h());
    let (x, y) = (((save.0 - all.x) * 1000 / all.w) as u32, ((save.1 - all.y) * 1000 / all.h) as u32);
    let at = Action::At { x, y, click: Click::Left };
    assert!(matches!(s.act(w.id, &at, Way::Front), Err(ScreenError::Failed(_))), "never without a picture");
    assert_eq!(s.picture(w.id), Err(ScreenError::Refused("the window shows a password field".into())));
    unsafe { let _ = ShowWindow(w.item(109), SW_HIDE); }
    s.picture(w.id).unwrap();
    assert_eq!(s.act(w.id, &at, Way::Background), Err(ScreenError::NeedsFront));
    s.act(w.id, &at, Way::Front).unwrap();
    assert_eq!(w.said("save "), "1");
    // What stands there now is something else.
    s.picture(w.id).unwrap();
    unsafe { let _ = ShowWindow(w.item(101), SW_HIDE); }
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(s.act(w.id, &at, Way::Front), Err(ScreenError::Stale));
}
