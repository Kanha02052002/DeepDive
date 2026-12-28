//! Reads the window that the caller names and prints timings and memory.
//! Usage: probe WINDOW_ID [times] [--list] [--apps]
use deepdive_screen::WindowsScreen;
use deepdive_types::Screen;
use std::time::Instant;
use windows::Win32::System::{ProcessStatus::*, Threading::*};

fn memory(label: &str) {
    unsafe {
        let mut m = PROCESS_MEMORY_COUNTERS_EX2::default();
        let n = size_of_val(&m) as u32;
        let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as *mut _, n);
        println!("{label}: private working set {:.2} MB, committed {:.2} MB", m.PrivateWorkingSetSize as f64 / 1048576., m.PrivateUsage as f64 / 1048576.);
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    memory("start");
    let mut s = WindowsScreen::new().unwrap();
    memory("created");
    if let Some(id) = args.first().and_then(|a| a.parse::<isize>().ok()) {
        let times = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(10);
        let mut took = Vec::new();
        for i in 0..times {
            let t = Instant::now();
            let snap = s.snapshot(id).unwrap();
            took.push(t.elapsed().as_secs_f64() * 1000.);
            if i == 0 {
                memory("first snapshot");
                println!("{} controls, {:.1} ms", snap.elements.len(), took[0]);
                if has("--list") {
                    for e in &snap.elements {
                        println!("  {:?} {:?} id={:?} help={:?} {:?} on={:?} filled={} pw={} dialog={} web={} enabled={} {:?}", e.role, e.name, e.automation_id, e.help, e.rect, e.on, e.filled, e.password, e.in_dialog, e.web, e.enabled, e.can);
                    }
                }
            }
        }
        println!("median of {times} snapshots: {:.1} ms", median(took));
        memory("after the snapshots");
        let ready: Vec<f64> = (0..10).map(|_| { let t = Instant::now(); let r = s.wait_ready(id, 5000, &|| false); assert_eq!(r, deepdive_types::Ready::Settled); t.elapsed().as_secs_f64() * 1000. }).collect();
        println!("median of 10 waits on a still window: {:.1} ms", median(ready));
        memory("after waiting");
        let cpu = || unsafe {
            let (mut a, mut b, mut k, mut u) = Default::default();
            GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).unwrap();
            [k, u].iter().map(|f| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e4).sum::<f64>()
        };
        let before = cpu();
        while s.wait_change(id, 300, &|| false) {}
        s.wait_change(id, 10_000, &|| false);
        println!("cpu time of the whole process while watching for 10 s: {:.0} ms", cpu() - before);
    }
    if has("--apps") {
        let t = Instant::now();
        let n = s.apps().len();
        println!("{n} apps in {:.0} ms", t.elapsed().as_secs_f64() * 1000.);
        memory("after the app list");
    }
}
