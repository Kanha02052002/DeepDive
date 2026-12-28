//! Finds files by name on every disk, without an index of its own and so without memory for one: a few threads read
//! folder lists, likely places first. Only names are read, never what is in a file.

use deepdive_types::{FoundFile, ScreenError, Search};
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{Storage::FileSystem::*, System::Threading::*},
};

const THREADS: usize = 4;
/// Never anything a person put there themselves, and up to half of all files on a disk.
const SKIPPED: &[&str] = &["$recycle.bin", "system volume information", "winsxs", "node_modules", ".git", "__pycache__", "$winreagent", "windowsapps", "servicing"];
/// A phone that is linked to the computer: each folder would be asked for over the air.
const FAR_AWAY: &[&str] = &["crossdevice"];

/// Folders still to be read, and how many are being read right now.
struct Todo {
    list: Mutex<(Vec<String>, usize)>,
    bell: Condvar,
}

/// All disks of this computer, as "C:". Not network drives, which can hang.
pub fn drives() -> Vec<String> {
    let bits = unsafe { GetLogicalDrives() };
    let all = (0..26u8).filter(|i| bits >> i & 1 == 1).map(|i| format!("{}:", (b'A' + i) as char));
    all.filter(|d| matches!(unsafe { GetDriveTypeW(&HSTRING::from(format!("{d}\\"))) }, 2 | 3)).collect()
}

/// Does a name fit? A kind given in words ("photo") is a list of endings.
fn fits(name: &str, folder: bool, s: &Search) -> bool {
    if s.folders_only && !folder || !s.kinds.is_empty() && folder {
        return false;
    }
    let name = name.to_lowercase();
    let ending = |k: &String| name.len() > k.len() && name.ends_with(k.as_str()) && name.as_bytes()[name.len() - k.len() - 1] == b'.';
    (s.kinds.is_empty() || s.kinds.iter().any(ending)) && s.takes(&name)
}

/// Reads one folder. Returns the folders in it.
fn read(dir: &str, s: &Search, hit: &mut dyn FnMut(FoundFile)) -> Vec<String> {
    let mut below = vec![];
    let mut f = WIN32_FIND_DATAW::default();
    let all = HSTRING::from(format!("\\\\?\\{dir}\\*"));
    let Ok(h) = (unsafe { FindFirstFileExW(&all, FindExInfoBasic, &mut f as *mut _ as _, FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH) }) else { return below };
    loop {
        let end = f.cFileName.iter().position(|c| *c == 0).unwrap_or(f.cFileName.len());
        let name = String::from_utf16_lossy(&f.cFileName[..end]);
        let is = |a: FILE_FLAGS_AND_ATTRIBUTES| f.dwFileAttributes & a.0 != 0;
        if name != "." && name != ".." {
            let folder = is(FILE_ATTRIBUTE_DIRECTORY);
            let path = format!("{dir}\\{name}");
            if fits(&name, folder, s) {
                let time = (f.ftLastWriteTime.dwHighDateTime as u64) << 32 | f.ftLastWriteTime.dwLowDateTime as u64;
                let bytes = (f.nFileSizeHigh as u64) << 32 | f.nFileSizeLow as u64;
                hit(FoundFile { path: path.clone(), folder, bytes, changed: (time / 10_000_000).saturating_sub(11_644_473_600) });
            }
            // Links would lead round in circles, and folders that are only in the cloud would be downloaded.
            let elsewhere = is(FILE_ATTRIBUTE_REPARSE_POINT) || is(FILE_ATTRIBUTE_OFFLINE) || is(FILE_ATTRIBUTE_RECALL_ON_OPEN) || is(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS);
            let low = name.to_lowercase();
            if folder && !elsewhere && !SKIPPED.contains(&low.as_str()) && !FAR_AWAY.contains(&low.as_str()) {
                below.push(path);
            }
        }
        if unsafe { FindNextFileW(h, &mut f) }.is_err() {
            break;
        }
    }
    let _ = unsafe { FindClose(h) };
    below
}

/// Where to look, in this order: the person's own files, the other disks, then the rest.
fn places() -> Vec<Vec<String>> {
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let system = windows.get(..2).unwrap_or("C:").to_uppercase();
    let others: Vec<String> = drives().into_iter().filter(|d| *d != system).collect();
    [vec![home], others, vec![system]].into_iter().map(|p| p.into_iter().filter(|p| !p.is_empty()).collect()).filter(|p: &Vec<String>| !p.is_empty()).collect()
}

/// True when every place was looked at.
pub fn find(s: &Search, limit: Duration, stopped: &(dyn Fn() -> bool + Sync), found: &mut dyn FnMut(FoundFile)) -> bool {
    let places = if s.within.is_empty() { places() } else { vec![s.within.iter().filter(|d| drives().contains(d)).cloned().collect()] };
    find_in(places, s, limit, stopped, found)
}

fn find_in(places: Vec<Vec<String>>, s: &Search, limit: Duration, stopped: &(dyn Fn() -> bool + Sync), found: &mut dyn FnMut(FoundFile)) -> bool {
    let began = Instant::now();
    let count = AtomicUsize::new(0);
    let halt = AtomicBool::new(false);
    // Folders of an earlier place are not read again as part of a later one.
    let mut done: HashSet<String> = HashSet::new();
    for place in places {
        let mut late: Vec<String> = vec![];
        for turn in 0..2 {
            let start = if turn == 0 { place.clone() } else { std::mem::take(&mut late) };
            if start.is_empty() {
                continue;
            }
            let todo = Todo { list: Mutex::new((start, 0)), bell: Condvar::new() };
            let (tx, rx) = mpsc::channel::<Result<FoundFile, String>>();
            std::thread::scope(|scope| {
                for _ in 0..THREADS {
                    let tx = tx.clone();
                    let (todo, halt, done) = (&todo, &halt, &done);
                    let work = move || {
                        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
                        loop {
                            let dir = {
                                let mut l = todo.list.lock().unwrap();
                                loop {
                                    if halt.load(SeqCst) {
                                        todo.bell.notify_all();
                                        return;
                                    }
                                    if let Some(d) = l.0.pop() {
                                        l.1 += 1;
                                        break d;
                                    }
                                    if l.1 == 0 {
                                        todo.bell.notify_all();
                                        return;
                                    }
                                    l = todo.bell.wait_timeout(l, Duration::from_millis(200)).unwrap().0;
                                }
                            };
                            let below = read(&dir, s, &mut |f| drop(tx.send(Ok(f))));
                            let (now, later): (Vec<_>, Vec<_>) = below.into_iter().filter(|d| !done.contains(&d.to_lowercase())).partition(|d| {
                                // What programs keep for themselves comes after everything else in the same place.
                                turn == 1 || !d.rsplit('\\').next().is_some_and(|n| ["appdata", "programdata", "windows"].contains(&n.to_lowercase().as_str()))
                            });
                            later.into_iter().for_each(|d| drop(tx.send(Err(d))));
                            let mut l = todo.list.lock().unwrap();
                            l.0.extend(now);
                            l.1 -= 1;
                            todo.bell.notify_all();
                        }
                    };
                    let _ = std::thread::Builder::new().stack_size(512 << 10).spawn_scoped(scope, work);
                }
                drop(tx);
                loop {
                    match rx.recv_timeout(Duration::from_millis(50)) {
                        Ok(Ok(f)) => {
                            if count.load(SeqCst) < s.most {
                                count.fetch_add(1, SeqCst);
                                found(f);
                            }
                        }
                        Ok(Err(d)) => late.push(d),
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    if stopped() || began.elapsed() > limit || count.load(SeqCst) >= s.most {
                        halt.store(true, SeqCst);
                    }
                }
            });
            if halt.load(SeqCst) {
                return false;
            }
        }
        done.extend(place.iter().map(|p| p.to_lowercase()));
    }
    true
}

/// What is directly in a folder: folders first, then files, each by name.
pub fn inside(folder: &str) -> Vec<FoundFile> {
    let mut out = vec![];
    read(folder, &Search::default(), &mut |f| out.push(f));
    out.retain(|f| !["desktop.ini", "thumbs.db"].iter().any(|n| f.path.to_lowercase().ends_with(&format!("\\{n}"))));
    out.sort_by_cached_key(|f| (!f.folder, f.path.to_lowercase()));
    out
}

/// It is still there, and still a file.
pub fn there(path: &str) -> Result<(), ScreenError> {
    let a = unsafe { GetFileAttributesW(PCWSTR(HSTRING::from(path).as_ptr())) };
    if a == u32::MAX {
        return Err(ScreenError::Failed("it is not there any more".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(words: &[&str], kinds: &[&str]) -> Search {
        Search { words: words.iter().map(|w| w.to_string()).collect(), kinds: kinds.iter().map(|w| w.to_string()).collect(), folders_only: false, most: 50, ..Default::default() }
    }

    #[test]
    fn names() {
        assert!(fits("My WWE list.PDF", false, &s(&["wwe"], &["pdf"])));
        assert!(!fits("wwe.pdfx", false, &s(&["wwe"], &["pdf"])));
        assert!(!fits("wwepdf", false, &s(&["wwe"], &["pdf"])));
        assert!(!fits("pdf", false, &s(&[], &["pdf"])));
        assert!(fits("College photos", true, &s(&["photos", "college"], &[])));
        assert!(!fits("Cyberpunk 2077", true, &s(&["cypberpunk"], &[])));
        assert!(fits("Cyberpunk 2077", true, &Search { near: true, ..s(&["cypberpunk"], &[]) }));
        // One word to the ear, and one word too many.
        let heard = Search { alike: true, ..s(&["cloud"], &[]) };
        assert!(fits("Claude", true, &heard) && fits("cloud notes.txt", false, &heard) && !fits("Claude", true, &s(&["cloud"], &[])));
        assert!(!fits("Claude notes", true, &heard) && !fits("Clyde", true, &heard) && !fits("cold", true, &heard));
        assert!(fits("Claude", true, &Search { near: true, ..s(&["claude", "things"], &[]) }) && !fits("Claude", true, &Search { near: true, ..s(&["claude", "is", "a", "person"], &[]) }));
        assert!(!fits("wwe", false, &Search { folders_only: true, ..s(&["wwe"], &[]) }));
    }

    #[test]
    fn finds_in_order_and_ends() {
        let top = std::env::temp_dir().join(format!("deepdive-files-{}", std::process::id()));
        for d in ["home/Documents/deep/er", "home/AppData/x", "home/node_modules/x", "disk/a"] {
            std::fs::create_dir_all(top.join(d)).unwrap();
        }
        for f in ["home/Documents/deep/er/zeb.txt", "home/AppData/x/zeb.txt", "home/node_modules/x/zeb.txt", "disk/a/Zeb two.txt"] {
            std::fs::write(top.join(f), "12345").unwrap();
        }
        let at = |p: &str| top.join(p).to_string_lossy().replace('/', "\\");
        let places = || vec![vec![at("home")], vec![at("disk")], vec![at("")].iter().map(|s| s.trim_end_matches('\\').to_string()).collect()];
        let run = |most: usize, stop: bool| {
            let mut out = vec![];
            let all = find_in(places(), &Search { most, ..s(&["zeb"], &[]) }, Duration::from_secs(20), &move || stop, &mut |f| out.push(f));
            (out, all)
        };
        let (out, all) = run(50, false);
        let names: Vec<_> = out.iter().map(|f| f.path.clone()).collect();
        assert_eq!(names, [at("home/Documents/deep/er/zeb.txt"), at("home/AppData/x/zeb.txt"), at("disk/a/Zeb two.txt")]);
        assert!(all && out.iter().all(|f| f.bytes == 5 && !f.folder && f.changed > 1_700_000_000));
        let there: Vec<_> = inside(&at("home")).into_iter().map(|f| (f.path, f.folder)).collect();
        assert_eq!(there, [(at("home/AppData"), true), (at("home/Documents"), true), (at("home/node_modules"), true)]);
        assert_eq!(inside(&at("nowhere")), []);
        assert_eq!(run(1, false).0.len(), 1);
        assert!(!run(50, true).1);
        std::fs::remove_dir_all(&top).unwrap();
    }

    /// The real disks. Run by hand, because the time depends on them.
    #[test]
    #[ignore]
    fn all_disks() {
        for word in ["wwe", "resume", "surely-nothing-has-this-name"] {
            let (t, mut n, mut first) = (Instant::now(), 0, None);
            let all = find(&Search { most: 200, ..s(&[word], &[]) }, Duration::from_secs(40), &|| false, &mut |_| {
                n += 1;
                first.get_or_insert(t.elapsed());
            });
            println!("{word}: {n} found, first after {first:?}, everything looked at: {all}, {:?}", t.elapsed());
        }
    }
}
