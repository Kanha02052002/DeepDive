//! Plays every state on the real screen with made-up events, and measures itself.
//!
//!     cargo run --release --example states              plays everything once, then quits
//!     cargo run --release --example states -- stay      stays until Quit is chosen
//!     cargo run --release --example states -- measure   also prints memory, processor time and frame times
//!     cargo run --release --example states -- repeat    everything 14 times, with the memory after each
//!     cargo run --release --example states -- rest      measures half a minute at rest; rest-still does so with movement off
//!     cargo run --release --example states -- settings  opens the settings window for a few seconds (this takes the keyboard)
//!
//!     cargo run --release --example states -- blend     clicks through the settings by itself and measures how evenly they change
//!
//! It never takes the keyboard by itself and keeps its settings in a temporary folder.
use deepdive_types::{config::Config, *};
use deepdive_ui::{Found, Past, Poster, Services, Ui, FRAMES, FRAME_US};
use std::sync::{atomic::Ordering::Relaxed, Arc};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::Power::POWERBROADCAST_SETTING;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::System::{ProcessStatus::*, Threading::*};

struct Meter {
    at: Instant,
    cpu: u64,
    frames: u64,
    us: u64,
    on: bool,
}

fn cpu() -> u64 {
    let mut t = [FILETIME::default(); 4];
    let [a, b, k, u] = &mut t;
    unsafe { GetProcessTimes(GetCurrentProcess(), a, b, k, u).unwrap() };
    let n = |f: &FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    n(&t[2]) + n(&t[3])
}

fn memory() -> (f64, f64) {
    let mut m = PROCESS_MEMORY_COUNTERS_EX2::default();
    let n = size_of_val(&m) as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as *mut _, n).unwrap() };
    (m.PrivateWorkingSetSize as f64 / 1048576.0, m.PrivateUsage as f64 / 1048576.0)
}

impl Meter {
    fn new(on: bool) -> Self {
        Self { at: Instant::now(), cpu: cpu(), frames: 0, us: 0, on }
    }
    fn lap(&mut self, what: &str) {
        let (s, c, f, us) = (self.at.elapsed().as_secs_f64(), cpu(), FRAMES.load(Relaxed), FRAME_US.load(Relaxed));
        let one = (c - self.cpu) as f64 / 1e7 / s * 100.0;
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        let n = f - self.frames;
        let (private, commit) = memory();
        if self.on {
            println!("{what:22} {private:5.2} MB private working set, {commit:5.2} MB committed, processor {:5.2}% ({one:.2}% of one core), {n:4} frames in {s:.1} s ({:.0} a second), {:.2} ms each",
                one / cores, n as f64 / s, if n > 0 { (us - self.us) as f64 / n as f64 / 1000.0 } else { 0.0 });
        }
        (self.at, self.cpu, self.frames, self.us) = (Instant::now(), cpu(), f, us);
    }
}

fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// This program's own island; another DeepDive may be running.
fn island() -> HWND {
    let mut h = HWND::default();
    loop {
        h = unsafe { FindWindowExW(None, h, w!("DeepDiveIsland"), None) }.expect("the island");
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if pid == std::process::id() {
            return h;
        }
    }
}

/// The settings window as it is on the screen at this moment.
fn picture(h: HWND) -> Vec<u8> {
    use windows::Win32::Graphics::Gdi::*;
    unsafe {
        let mut r = RECT::default();
        GetClientRect(h, &mut r).unwrap();
        let from = GetDC(h);
        let to = CreateCompatibleDC(from);
        let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: r.right, biHeight: -r.bottom, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let b = CreateDIBSection(to, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let old = SelectObject(to, b);
        BitBlt(to, 0, 0, r.right, r.bottom, from, 0, 0, SRCCOPY).unwrap();
        let _ = GdiFlush();
        let px = std::slice::from_raw_parts(bits as *const u8, (r.right * r.bottom * 4) as usize).to_vec();
        SelectObject(to, old);
        let _ = DeleteObject(b);
        let _ = DeleteDC(to);
        ReleaseDC(h, from);
        px
    }
}

/// Clicks through this program's own settings window and compares every picture of it with the one before.
fn blend() {
    let mut h = HWND::default();
    loop {
        h = unsafe { FindWindowExW(None, h, w!("DeepDiveSettings"), None) }.expect("the settings");
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if pid == std::process::id() {
            break;
        }
    }
    let k = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(h) } as f32 / 96.0;
    let at = |x: f32, y: f32| LPARAM(((y * k) as isize) << 16 | (x * k) as isize);
    let post = |m, w: usize, l| unsafe { PostMessageW(h, m, WPARAM(w), l).unwrap() };
    let watch = |what: &str, act: &dyn Fn()| {
        let first = picture(h);
        let (mut last, mut steps, t) = (first.clone(), Vec::new(), Instant::now());
        act();
        while t.elapsed() < Duration::from_millis(450) {
            wait(4);
            let now = picture(h);
            let step: u64 = now.iter().zip(&last).map(|(a, b)| a.abs_diff(*b) as u64).sum();
            if step > 0 {
                if let Ok(dir) = std::env::var("BLEND_PICTURES") {
                    if steps.iter().all(|s: &(u64, u128)| s.0 < step) {
                        let name = what.replace(' ', "-");
                        std::fs::write(format!("{dir}/{name}-before.raw"), &last).unwrap();
                        std::fs::write(format!("{dir}/{name}-after.raw"), &now).unwrap();
                    }
                }
                steps.push((step, t.elapsed().as_millis()));
            }
            last = now;
        }
        if let Ok(dir) = std::env::var("BLEND_PICTURES") {
            std::fs::write(format!("{dir}/{}-end.raw", what.replace(' ', "-")), &last).unwrap();
            println!("  {steps:?}");
        }
        let all: u64 = steps.iter().map(|s| s.0).sum();
        let most = steps.iter().map(|s| s.0).max().unwrap_or(0);
        println!("{what:26} {:2} pictures over {:3} ms, the biggest step {:3.0}% of the change", steps.len(), steps.last().map_or(0, |s| s.1), most as f64 * 100.0 / all.max(1) as f64);
    };
    for y in [100.0, 140.0, 180.0, 220.0, 260.0, 300.0, 100.0] {
        watch(&format!("click at {y}"), &|| { post(WM_LBUTTONDOWN, 1, at(90.0, y)); post(WM_LBUTTONUP, 0, at(90.0, y)); });
    }
    post(WM_LBUTTONDOWN, 1, at(90.0, 170.0));
    post(WM_LBUTTONUP, 0, at(90.0, 170.0));
    wait(60);
    post(WM_LBUTTONDOWN, 1, at(400.0, 152.0));
    post(WM_LBUTTONUP, 0, at(400.0, 152.0));
    wait(120);
    let mut g = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(h, None), &mut g).unwrap() };
    let mut name = [0u16; 32];
    let n = unsafe { GetClassNameW(g.hwndFocus, &mut name) } as usize;
    println!("an early click reaches the field: {}", String::from_utf16_lossy(&name[..n]) == "Edit");
    for _ in 0..3 {
        watch("wheel down", &|| post(WM_MOUSEWHEEL, (-120i32 << 16) as u32 as usize, LPARAM(0)));
    }
    watch("wheel up", &|| post(WM_MOUSEWHEEL, (480i32 << 16) as u32 as usize, LPARAM(0)));
}

/// Tells the island that the screen was locked or switched off, as Windows does, and counts what it still draws.
fn unseen() {
    let count = |what: &str| {
        wait(400);
        let n = FRAMES.load(Relaxed);
        wait(2000);
        println!("{what:22} {} frames in 2 s", FRAMES.load(Relaxed) - n);
    };
    let power = |on: u32| {
        let s = POWERBROADCAST_SETTING { DataLength: 4, Data: [on as u8], ..Default::default() };
        unsafe { SendMessageW(island(), WM_POWERBROADCAST, WPARAM(PBT_POWERSETTINGCHANGE as usize), LPARAM(&s as *const _ as isize)) };
    };
    let session = |what: usize| unsafe { SendMessageW(island(), WM_WTSSESSION_CHANGE, WPARAM(what), LPARAM(0)) };
    count("seen");
    power(0);
    count("the screen is off");
    power(1);
    count("on again");
    session(7);
    count("locked");
    session(8);
    count("unlocked");
}

fn play(p: &Poster, m: &mut Meter, long: bool) {
    let idle = if long { 5000 } else { 1200 };
    let say = |e| p.post(e);
    let start = |job, request: &str, background| p.post(Event::Started { job, request: request.into(), background, tag: String::new() });
    let point = |job, x, y, w, h, label: &str| p.post(Event::Point { job, rect: Rect { x, y, w, h }, label: label.into() });
    wait(800);
    m.lap("starting");
    wait(idle);
    m.lap("at rest");

    say(Event::State { state: State::Listening });
    for i in 0..90 {
        let t = i as f32 / 9.0;
        say(Event::Loudness { level: ((t * 2.1).sin() * (t * 0.7).cos()).abs() * 0.8 + 0.1 });
        wait(33);
    }
    m.lap("listening");
    say(Event::State { state: State::Thinking });
    say(Event::Heard { text: "Save this as plan and close it".into(), confidence: 0.93 });
    wait(1500);
    m.lap("thinking");

    start(1, "Save this as plan and close it", false);
    let steps = [("Press \"File\"", 300, 200, 60, 28, "File"), ("Press \"Save as\"", 320, 420, 190, 30, "Save as"), ("Type plan in \"File name\"", 900, 760, 420, 32, "File name")];
    for (i, (text, x, y, w, h, label)) in steps.into_iter().enumerate() {
        say(Event::Step { job: 1, number: i as u32 + 1, of: 4, text: text.into() });
        say(Event::Chose { job: 1, what: label.into(), sure: Some(0.94) });
        point(1, x, y, w, h, label);
        wait(700);
        say(Event::State { state: State::Acting });
        wait(500);
        say(Event::State { state: State::Waiting });
        wait(500);
    }
    m.lap("working");
    say(Event::Step { job: 1, number: 4, of: 4, text: "Press \"Close\"".into() });
    point(1, 1500, 120, 46, 32, "Close");
    say(Event::Ask { job: 1, ask: 1, question: "Press \"Don't save\" in Notepad?".into(), reason: "What you typed since the last save would be lost. This cannot be undone.".into() });
    wait(700);
    m.lap("a question appears");
    wait(idle.min(1500));
    m.lap("a question settles");
    wait(idle.min(3000));
    m.lap("a question waits");
    say(Event::Note { job: 1, text: "Saved as plan and closed".into(), problem: false });
    say(Event::Finished { job: 1, ok: true, can_undo: 2 });
    wait(2500);
    m.lap("result");

    start(2, "What is on this page?", false);
    let answer = "The window shows three invoices. Two are paid. The third, from Norrland Paper, is due on Friday and comes to 4,180 kr. ".repeat(if long { 6 } else { 2 });
    for w in answer.split_inclusive(' ') {
        say(Event::Reply { job: 2, text: w.into(), last: false });
        wait(35);
    }
    say(Event::Reply { job: 2, text: String::new(), last: true });
    say(Event::Finished { job: 2, ok: true, can_undo: 0 });
    m.lap("answer streams in");
    wait(1500);

    start(3, "Rename the photos from the trip", true);
    wait(500);
    start(4, "Tell me when the download has finished", true);
    say(Event::Step { job: 3, number: 4, of: 9, text: "Type \"Lofoten 04\" in \"Name\"".into() });
    wait(1200);
    say(Event::Started { job: 5, request: "Press Next".into(), background: false, tag: "mcp-7".into() });
    say(Event::Note { job: 5, text: "Notepad is still loading, so nothing was pressed".into(), problem: true });
    say(Event::Finished { job: 5, ok: false, can_undo: 0 });
    wait(2500);
    m.lap("problem");
    say(Event::Finished { job: 3, ok: true, can_undo: 0 });
    say(Event::Finished { job: 4, ok: true, can_undo: 0 });
    wait(1500);
    if long {
        wait(14000);
        m.lap("winding down");
        wait(6000);
        m.lap("at rest again");
    }
}

fn main() {
    let how = std::env::args().nth(1).unwrap_or_default();
    let home = std::env::temp_dir().join(format!("deepdive-states-{}", std::process::id()));
    std::env::set_var("DEEPDIVE_HOME", &home);
    let mut config = Config::default();
    // Not a key anyone has, so nothing the person presses is taken away while this runs.
    config.shortcut = "ctrl+alt+f24".into();
    if how == "blend" {
        config.apps.block = vec!["outlook".into(), "a program with a long name".into()];
        (config.look.place, config.look.hide) = ("right".into(), true);
    }
    if how.starts_with("rest") {
        config.look.place = "right".into(); // beside a DeepDive that is in use
        config.look.motion = how == "rest";
    }
    config.save().unwrap();
    let ui = Ui::new(&config, Arc::new(|c| println!("  asked for: {c:?}"))).services(Services {
        save_key: Box::new(|name, _| { println!("  a key for {name}"); Ok(()) }),
        found: Box::new(|_| vec![Found { kind: deepdive_types::config::Kind::Ollama, url: String::new(), models: vec!["qwen3.5:0.8b".into()] }]),
        history: Box::new(|_| vec![Past { when: "Today, 14:05".into(), request: "Save this as plan".into(), result: "Done in 3 steps".into() }]),
        ..Default::default()
    });
    let (poster, stay, measure) = (ui.poster(), how == "stay", how == "measure");
    let how = how.clone();
    std::thread::spawn(move || {
        if how == "blend" {
            let was = unsafe { GetForegroundWindow() };
            wait(800);
            poster.menu(5);
            wait(1800);
            let mut m = Meter::new(true);
            blend();
            m.lap("changing settings");
            unsafe {
                let _ = SetForegroundWindow(was);
            }
        } else if how == "settings" {
            let mut m = Meter::new(true);
            wait(1500);
            poster.menu(5);
            wait(1500);
            m.lap("settings open");
            wait(2000);
            m.lap("settings at rest");
        } else if how == "rest" || how == "rest-still" {
            let mut m = Meter::new(true);
            wait(3000);
            m.lap("starting");
            wait(30000);
            m.lap(if how == "rest" { "at rest, moving" } else { "at rest, standing" });
            if how == "rest" { unseen(); }
        } else if how == "repeat" {
            // Does anything pile up? Every state many times, with the memory at rest after each round.
            for i in 1..=14 {
                play(&poster, &mut Meter::new(false), false);
                wait(16000);
                let mut m = Meter::new(true);
                wait(500);
                m.lap(&format!("at rest, round {i}"));
                let count = |k| unsafe { windows::Win32::System::Threading::GetGuiResources(GetCurrentProcess(), k) };
                println!("round {i}: {} drawing objects, {} window objects", count(GR_GDIOBJECTS), count(GR_USEROBJECTS));
            }
        } else {
            play(&poster, &mut Meter::new(measure), measure);
        }
        if !stay {
            poster.quit();
        }
    });
    ui.run();
    let _ = std::fs::remove_dir_all(home);
}
