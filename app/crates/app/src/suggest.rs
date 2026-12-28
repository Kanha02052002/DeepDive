//! Apps and files for what is being typed into the island. Looks only at names, only on this computer.

use deepdive_screen::{app_names, find_files};
use deepdive_types::{safe_file, Search};
use deepdive_ui::{
    pick::{fits, parts},
    Hit, HitKind,
};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering::Relaxed},
        Mutex,
    },
    time::{Duration, Instant},
};

/// Long enough for the person's own folders; nobody waits longer for a suggestion.
const LIMIT: Duration = Duration::from_millis(1200);
const FILES: usize = 4;
static APPS: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);

fn apps(fresh: bool) -> Vec<String> {
    let mut a = APPS.lock().unwrap();
    if a.as_ref().is_none_or(|a| fresh && a.0.elapsed() > Duration::from_secs(120)) {
        *a = Some((Instant::now(), app_names()));
    }
    a.as_ref().map(|a| a.1.clone()).unwrap_or_default()
}

/// The two apps that fit best: names that begin with it first, then short ones.
fn best_apps(all: &[String], typed: &str) -> Vec<Hit> {
    let (parts, low) = (parts(typed), typed.to_lowercase());
    let mut fit: Vec<&String> = all.iter().filter(|n| fits(n, &parts)).collect();
    fit.sort_by_key(|n| {
        let name = n.to_lowercase();
        (name.starts_with("uninstall") || name.contains("readme"), !name.starts_with(&low), name.len())
    });
    fit.dedup();
    fit.into_iter().take(2).map(|n| Hit { kind: HitKind::App, name: n.clone(), place: "App".into(), path: String::new(), open: true }).collect()
}

/// What programs keep for themselves is of no use here.
fn own(path: &str) -> bool {
    let low = path.to_lowercase();
    !["\\.", "\\appdata\\", "\\windows\\", "\\program files", "\\programdata\\", "\\site-packages\\", "\\target\\", "~$"].iter().any(|d| low.contains(d))
}

/// The folder it is in, in the way people say it.
fn place(path: &str) -> String {
    let dir = path.rsplit_once('\\').map_or("", |p| p.0);
    let name = dir.rsplit('\\').next().unwrap_or("");
    if name.len() == 2 && name.ends_with(':') { format!("Disk {name}") } else { name.into() }
}

pub fn suggest(typed: &str, wanted: &(dyn Fn() -> bool + Sync), found: &mut dyn FnMut(Vec<Hit>)) {
    let parts = parts(typed);
    if parts.is_empty() {
        apps(true); // the box has just opened
        return;
    }
    let mut hits = best_apps(&apps(false), typed);
    if !hits.is_empty() && wanted() {
        found(hits.clone());
    }
    // A sentence is a request, not the name of a file.
    if parts.len() > 3 {
        return;
    }
    let full = AtomicUsize::new(0);
    let stop = || !wanted() || full.load(Relaxed) >= FILES;
    find_files(&Search { words: parts.clone(), kinds: vec![], folders_only: false, most: 400, ..Default::default() }, LIMIT, &stop, &mut |f| {
        let name = f.path.rsplit('\\').next().unwrap_or("").to_string();
        if full.load(Relaxed) < FILES && wanted() && own(&f.path) && fits(&name, &parts) {
            full.fetch_add(1, Relaxed);
            let kind = if f.folder { HitKind::Folder } else { HitKind::File };
            hits.push(Hit { kind, name, place: place(&f.path), open: !f.folder && safe_file(&f.path), path: f.path });
            found(hits.clone());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_requests_need_no_model() {
        for (request, _) in deepdive_ui::pick::QUICK {
            let steps = deepdive_brain::reads_as(request);
            assert!(steps.len() == 1 && steps[0] != "press", "{request:?} is read as {steps:?}");
        }
        for request in ["google wwe", "number 2", "open Calculator"] {
            assert_eq!(deepdive_brain::reads_as(request).len(), 1, "{request}");
        }
    }

    #[test]
    fn apps_that_begin_with_it_come_first() {
        let all = ["Uninstall Note", "OneNote for Windows", "Notepad", "Notes", "Sticky Notes"].map(String::from);
        let names = |t: &str| best_apps(&all, t).into_iter().map(|h| h.name).collect::<Vec<_>>();
        assert_eq!(names("note"), ["Notes", "Notepad"]);
        assert_eq!(names("sti no"), ["Sticky Notes"]);
        assert!(names("zebra").is_empty());
    }

    #[test]
    fn places_and_what_is_left_out() {
        assert_eq!(place("C:\\Users\\a\\Documents\\x.pdf"), "Documents");
        assert_eq!(place("D:\\x.pdf"), "Disk D:");
        assert!(own("C:\\Users\\a\\Documents\\x.pdf") && !own("C:\\Users\\a\\AppData\\x.pdf") && !own("C:\\Users\\a\\.cache\\x.pdf"));
    }

    /// On the real disks: how soon the first one is there, and that it ends when nobody wants it any more.
    #[test]
    #[ignore]
    fn for_real() {
        let t = Instant::now();
        suggest("", &|| true, &mut |_| {});
        println!("the list of apps took {:?}", t.elapsed());
        for typed in ["not", "calc", "wwe", "doc", "zzqq"] {
            let (t, mut last) = (Instant::now(), vec![]);
            let mut first = None;
            suggest(typed, &|| true, &mut |h| {
                first.get_or_insert(t.elapsed());
                last = h;
            });
            println!("{typed}: first after {first:?}, all after {:?}, {} apps and {} files", t.elapsed(), last.iter().filter(|h| h.kind == HitKind::App).count(), last.iter().filter(|h| h.kind != HitKind::App).count());
            assert!(t.elapsed() < Duration::from_millis(2500));
        }
        let t = Instant::now();
        suggest("zzqq", &|| t.elapsed() < Duration::from_millis(100), &mut |_| {});
        assert!(t.elapsed() < Duration::from_millis(600), "did not stop: {:?}", t.elapsed());
    }
}
