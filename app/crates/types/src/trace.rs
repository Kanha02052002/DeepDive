//! A diary of what each part did, to find out later why something went wrong: `%USERPROFILE%\.deepdive\logs\2026-12-28.log`.
//! It stays on this computer. Passwords, keys and what is typed into programs are left out, and nothing overheard while
//! waiting for the name is written down. Off until a program calls `start`, so tests never write one.

use std::{
    fmt::Display,
    io::Write,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};

static ON: AtomicBool = AtomicBool::new(false);
/// A day's file never grows beyond this.
const MOST: u64 = 8 << 20;

#[repr(C)]
#[derive(Default)]
struct Clock {
    year: u16,
    month: u16,
    weekday: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    ms: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(to: *mut Clock);
}

fn now() -> Clock {
    let mut c = Clock::default();
    unsafe { GetLocalTime(&mut c) };
    c
}

/// "It is 21:12 on Monday, 28 December 2026."
pub fn clock() -> String {
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let c = now();
    let of = |all: &[&'static str], n: usize| all.get(n).copied().unwrap_or("");
    format!("It is {}:{:02} on {}, {} {} {}.", c.hour, c.minute, of(&DAYS, c.weekday as usize), c.day, of(&MONTHS, (c.month as usize).wrapping_sub(1)), c.year)
}

pub fn folder() -> PathBuf {
    crate::config::home().join("logs")
}

/// Begins writing, or stops. Files older than `days` are deleted; nothing else in the folder is touched.
pub fn start(on: bool, days: u32) {
    ON.store(on && days > 0, Relaxed);
    let mut ours: Vec<PathBuf> = std::fs::read_dir(folder()).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| day_of(p).is_some()).collect();
    ours.sort();
    let old = ours.len().saturating_sub(days as usize);
    for f in &ours[..old] {
        let _ = std::fs::remove_file(f);
    }
}

fn day_of(p: &std::path::Path) -> Option<&str> {
    let name = p.file_name()?.to_str()?;
    let day = name.strip_suffix(".log")?;
    (day.len() == 10 && day.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })).then_some(day)
}

pub fn on() -> bool {
    ON.load(Relaxed)
}

/// One line: when, which part, what. Never fails and never says so: a diary must not get in the way.
pub fn log(part: &str, what: impl Display) {
    if !on() {
        return;
    }
    let c = now();
    let line = format!("{:02}:{:02}:{:02}.{:03}  {part:<7} {}\n", c.hour, c.minute, c.second, c.ms, clean(&what.to_string()));
    let dir = folder();
    let path = dir.join(format!("{:04}-{:02}-{:02}.log", c.year, c.month, c.day));
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MOST) || std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    // One write, so that the helper and the app cannot mix their lines.
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}

/// On one line, not endless, and without anything that looks like a key.
pub fn clean(text: &str) -> String {
    const KEYS: &[&str] = &["sk-", "sk_", "gsk_", "hf_", "ghp_", "gho_", "github_pat_", "AIza", "xox", "AKIA", "Bearer"];
    let secret = |w: &str| {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric());
        let long = w.len() >= 24 && w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') && w.bytes().any(|b| b.is_ascii_digit()) && w.bytes().any(|b| b.is_ascii_alphabetic());
        long || w.len() > 8 && KEYS.iter().any(|k| w.starts_with(k))
    };
    let mut out = String::new();
    for w in text.replace(['\n', '\r'], " / ").split(' ') {
        if !out.is_empty() {
            out.push(' ');
        }
        out += if secret(w) { "[hidden]" } else { w };
    }
    if out.chars().count() > 2000 { out.chars().take(2000).collect::<String>() + " [cut]" } else { out }
}

/// A request as it may be written down: what is to be typed becomes its length, because it may be a password.
pub fn request(text: &str) -> String {
    let low = text.to_lowercase();
    // A letter can take another number of bytes in lower case; then the places no longer match.
    if low.len() != text.len() {
        return if ["type", "write", "enter", "password"].iter().any(|w| low.contains(w)) { "[not written down]".into() } else { text.into() };
    }
    // "Press Enter" is a key; "enter my name" is not.
    let key = |at: usize| ["press ", "hit ", "the "].iter().any(|p| low[..at].ends_with(p)) && low[at..].starts_with("enter");
    let whole = |at: usize, n: usize| !low[..at].ends_with(char::is_alphanumeric) && !low[at + n..].starts_with(char::is_alphanumeric) && !key(at);
    let find = |w: &str| low.match_indices(w).map(|m| m.0).find(|&at| whole(at, w.len())).map(|at| at + w.len());
    let Some(from) = ["type", "write", "enter", "password", "passcode", "pin", "replace"].iter().filter_map(|w| find(w)).min() else { return text.into() };
    let typed = text[from..].trim();
    if typed.is_empty() { text.into() } else { format!("{} [{} letters]", &text[..from], typed.chars().count()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_stay_out() {
        assert_eq!(clean("key sk-abc123def456 used\nfine"), "key [hidden] used / fine");
        assert_eq!(clean("token a1b2c3d4e5f6a7b8c9d0e1f2a3 ok"), "token [hidden] ok");
        assert_eq!(clean("opened D:\\Claude\\notes.txt in 120 ms"), "opened D:\\Claude\\notes.txt in 120 ms");
        assert!(clean(&"word ".repeat(2000)).ends_with("[cut]"));
        assert_eq!(request("open Notepad and type my secret"), "open Notepad and type [9 letters]");
        assert_eq!(request("my password is x"), "my password [4 letters]");
        assert_eq!(request("find the folder claude"), "find the folder claude");
        assert_eq!(request("open the typewriter app"), "open the typewriter app");
        assert_eq!(request("Type"), "Type");
        assert_eq!(request("press enter and open Paint"), "press enter and open Paint");
        assert_eq!(request("press enter, then enter 1234"), "press enter, then enter [4 letters]");
    }

    #[test]
    fn nothing_is_written_before_it_is_started() {
        assert!(!on());
        log("test", "this must not appear");
    }

    #[test]
    fn only_our_files() {
        for (name, ours) in [("2026-12-28.log", true), ("notes.log", false), ("2026-12-28.jsonl", false), ("2026_12_28.log", false)] {
            assert_eq!(day_of(std::path::Path::new(name)).is_some(), ours, "{name}");
        }
    }
}
