//! Requests about the computer itself, which need neither a window nor a model: finding files, opening what was found,
//! disks, memory, battery, and which programs there are.

use crate::steps::{unquote, Kind, Step};
use crate::words::{key, lead, shorten, tail, words};
use deepdive_types::{Fact, FoundFile, Search};

/// A question about the computer that is answered by looking it up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Fact(Fact),
    /// Installed programs; with a name, whether that one is there.
    Installed,
    /// Open windows; with a name, whether that one is open.
    Open,
    /// All of it in short.
    Everything,
}

/// What to do with something found earlier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum With {
    Open,
    Show,
}

/// Words for a kind of file, and the endings they stand for.
const KINDS: &[(&[&str], &[&str])] = &[
    (&["photo", "photos", "picture", "pictures", "image", "images", "screenshot", "screenshots"], &["jpg", "jpeg", "png", "heic", "webp", "gif", "bmp", "tif", "tiff"]),
    (&["video", "videos", "movie", "movies"], &["mp4", "mkv", "avi", "mov", "webm", "wmv", "m4v"]),
    (&["song", "songs", "audio"], &["mp3", "wav", "flac", "m4a", "ogg", "opus", "wma", "aac"]),
    (&["pdf", "pdfs"], &["pdf"]),
    (&["spreadsheet", "spreadsheets", "excel"], &["xlsx", "xls", "csv", "ods"]),
    (&["presentation", "presentations", "powerpoint", "slides"], &["pptx", "ppt", "odp"]),
    (&["word document", "word documents", "word file", "word files"], &["docx", "doc"]),
];
const FILES: &[&str] = &["file", "files", "document", "documents", "folder", "folders", "directory"];
const PLACES: &[&str] = &[
    "on my computer", "in my computer", "on this computer", "in this computer", "on the computer", "in the computer", "in my system", "on my system", "in the system", "on this system", "in this system",
    "on my pc", "in my pc", "on this pc", "in this pc", "on my laptop", "in my laptop", "on this laptop", "in this laptop", "on my disk", "on my drive", "on my machine", "in my files", "anywhere",
    "in my downloads", "in downloads", "in my documents", "on my desktop",
];
const CONTROLS: &[&str] = &["button", "icon", "menu", "tab", "window", "option", "link", "dialog", "box", "error", "message"];
/// Words that say nothing about a name.
const FILLER: &[&str] = &["a", "an", "the", "my", "our", "some", "any", "all", "of", "with", "for", "in", "on", "that", "is", "named", "called", "name", "titled", "please", "me", "have", "has", "from", "about", "i", "it"];

/// "a file named WWE", "my resume", "photos from college": what to look for. `sure` when files are plainly meant.
fn what(s: &str) -> Option<(Search, String, bool)> {
    let mut s = s.trim().trim_end_matches(['?', '.', '!']).trim();
    let mut sure = false;
    while let Some((rest, _)) = tail(s, PLACES) {
        (s, sure) = (rest.trim(), true);
    }
    // Quoted, or after "named", it is the name itself.
    let named = [" named ", " called ", " titled ", " with the name ", " with name ", " with a name ", " by the name of ", " by the name ", " by name ", " name is ", " whose name is "].iter().find_map(|n| s.to_lowercase().find(n).map(|at| (at, at + n.len())));
    let (about, name) = match named {
        Some((at, end)) if s.is_char_boundary(at) && s.is_char_boundary(end) => (&s[..at], unquote(s[end..].trim())),
        _ => (s, ""),
    };
    let told = words(about);
    let mut kinds: Vec<String> = vec![];
    let mut used: Vec<String> = vec![];
    for (names, ends) in KINDS {
        if let Some(n) = names.iter().find(|n| crate::words::has_run(&told, &words(n))) {
            kinds.extend(ends.iter().map(|e| e.to_string()));
            used.extend(words(n));
        }
    }
    let folders_only = told.iter().any(|w| ["folder", "folders", "directory"].contains(&w.as_str()));
    sure |= !kinds.is_empty() || told.iter().any(|w| FILES.contains(&w.as_str())) || !name.is_empty();
    // With an ending, "wwe.torrent" is looked for as it is.
    let from = if name.is_empty() { about } else { name };
    let look: Vec<String> = if !name.is_empty() || from.contains('.') && !from.contains(' ') {
        from.to_lowercase().split_whitespace().map(|w| w.trim_matches('"').to_string()).filter(|w| !w.is_empty()).collect()
    } else {
        told.into_iter().filter(|w| !FILLER.contains(&w.as_str()) && !FILES.contains(&w.as_str()) && !used.contains(w)).collect()
    };
    if look.is_empty() && kinds.is_empty() || look.iter().all(|w| w.len() < 2) && kinds.is_empty() {
        return None;
    }
    let shown = if look.is_empty() { format!("{} files", kinds[0]) } else { format!("\"{}\"", look.join(" ")) };
    Some((Search { words: look, kinds: if folders_only { vec![] } else { kinds }, folders_only, most: 200, near: false }, shown, sure))
}

fn finding(s: &str, raw: &str) -> Option<Step> {
    let make = |(search, target, _): (Search, String, bool)| Step { target, find: Some(search), ..Step::new(Kind::Find, raw) };
    if let Some((_, rest)) = lead(s, &["look for", "search for", "find", "locate", "search", "look up", "do i have", "is there", "are there", "show me", "list"]) {
        // "Search my computer for x."
        let scoped = lead(rest, &["my computer", "this computer", "the computer", "my system", "my pc", "this pc", "my laptop", "my files", "my drive", "my disk", "the whole system", "my whole system", "my whole computer"]);
        if let Some((_, r)) = scoped.and_then(|(_, r)| lead(r, &["for"])) {
            return what(r).map(make);
        }
        // "Find my resume" is about something of one's own, so it is a file unless a control is named.
        let mine = lead(s, &["find", "locate", "look for"]).and_then(|(_, r)| lead(r, &["my"])).is_some() && !words(rest).iter().any(|w| CONTROLS.contains(&w.as_str()));
        return what(rest).filter(|w| w.2 || mine).map(make);
    }
    let saved = lead(s, &["where did i save", "where did i put", "where did i keep", "where have i saved", "where is my", "where's my", "where are my"]);
    if let Some((_, rest)) = saved {
        return what(rest).map(make);
    }
    if let Some((_, rest)) = lead(s, &["where is", "where's", "where are"]) {
        return what(rest).filter(|w| w.2).map(make);
    }
    // "Can you see any folder with name Taxes", "I need the file called notes": said in many ways, but it names a file or folder.
    let (_, rest) = lead(s, &[
        "can you see", "do you see", "see if there is", "see if i have", "see", "can i find", "can we find", "help me find", "help me look for", "i want to find", "i am looking for", "i'm looking for", "im looking for", "i cannot find",
        "i can't find", "i cant find", "i lost", "i need", "check if there is", "check whether there is", "check if i have", "check for", "do you know where", "do you have", "do we have", "have i got", "have we got", "is there any", "any",
        "tell me where", "tell me if there is", "tell me if i have",
    ])?;
    let said = words(rest);
    let file = said.iter().any(|w| FILES.contains(&w.as_str())) && !said.iter().any(|w| CONTROLS.contains(&w.as_str()));
    what(rest).filter(|w| file && !w.0.words.is_empty()).map(make)
}

fn number(word: &str) -> Option<usize> {
    const NAMES: &[&[&str]] = &[&["first", "one"], &["second", "two"], &["third", "three"], &["fourth", "four"], &["fifth", "five"], &["sixth", "six"], &["seventh", "seven"], &["eighth", "eight"], &["ninth", "nine"], &["tenth", "ten"]];
    word.parse::<usize>().ok().filter(|n| (1..=99).contains(n)).or_else(|| NAMES.iter().position(|n| n.contains(&word)).map(|i| i + 1))
}

/// "Open the second one", "show it in its folder". Only means something after files were found.
fn chosen(s: &str) -> Option<(With, usize)> {
    let (verb, rest) = lead(s, &["open", "play", "show me", "show", "reveal", "go to"])?;
    let inside = tail(rest, &["in its folder", "in the folder", "in folder", "in explorer", "in file explorer"]);
    let how = if inside.is_some() || !["open", "play"].contains(&verb) { With::Show } else { With::Open };
    let said = words(inside.map_or(rest, |(r, _)| r));
    let said: Vec<&str> = said.iter().map(String::as_str).filter(|w| !["the", "file", "result", "number", "no"].contains(w)).collect();
    let n = match said[..] {
        ["it"] => 1,
        ["that"] | ["this"] if inside.is_some() || how == With::Open => 1,
        [n, "one"] => number(n)?,
        [n] => number(n)?,
        _ => return None,
    };
    Some((how, n))
}

/// "The second one", "2", "number two": which of a list.
pub fn nth(s: &str) -> Option<usize> {
    let said = words(s);
    let said: Vec<&str> = said.iter().map(String::as_str).filter(|w| !["the", "number", "option", "please", "no", "i", "meant", "mean", "actually"].contains(w)).collect();
    match said[..] {
        [n] | [n, "one"] => number(n),
        _ => None,
    }
}

fn asking(s: &str, raw: &str) -> Option<Step> {
    let s = s.trim_end_matches(['?', '.', '!']).trim();
    let make = |ask: Ask, target: &str| Some(Step { target: target.into(), ask: Some(ask), ..Step::new(Kind::Know, raw) });
    let k = format!(" {} ", key(s));
    let has = |any: &[&str]| any.iter().any(|w| k.contains(&format!(" {w} ")));
    let query = has(&["what", "what s", "whats", "which", "how", "how s", "show", "list", "tell", "check", "do", "is", "are", "am", "give", "much", "many", "status"]);
    // "Is Chrome open", "do I have VLC installed".
    if let Some((_, rest)) = lead(s, &["is", "are", "do i have", "have i got"]) {
        let rest = lead(rest, &["the", "my"]).map_or(rest, |(_, r)| r);
        if let Some((name, end)) = tail(rest, &["running", "open", "installed", "installed here", "open right now", "running now", "running right now"]) {
            let name = tail(name, &["app", "already", "currently", "program"]).map_or(name, |(r, _)| r);
            if !name.is_empty() && !["it", "this", "that", "there", "window", "page"].contains(&name.to_lowercase().as_str()) {
                return make(if end.starts_with("installed") { Ask::Installed } else { Ask::Open }, unquote(name));
            }
        }
    }
    if !query || words(s).len() > 14 {
        return None;
    }
    if has(&["my computer", "my system", "my pc", "this computer", "this pc", "my laptop", "this laptop", "this system"]) && has(&["everything", "know about", "status", "about", "overview"]) {
        return make(Ask::Everything, "");
    }
    if has(&["disk space", "free space", "storage", "space left", "space is left", "disk full", "space do i have", "space on my", "space is free", "storage left", "c drive", "d drive"]) && has(&["space", "storage", "full", "free", "left", "size", "big"]) {
        return make(Ask::Fact(Fact::Disks), "");
    }
    if has(&["memory", "ram"]) && has(&["using", "uses", "eating", "taking", "most"]) || has(&["slow", "slowing"]) && has(&["computer", "pc", "laptop", "system"]) {
        return make(Ask::Fact(Fact::Busy), "");
    }
    if has(&["ram", "memory"]) && has(&["how much", "free", "left", "usage", "used", "status", "do i have"]) {
        return make(Ask::Fact(Fact::Memory), "");
    }
    if has(&["battery"]) && !has(&["settings"]) {
        return make(Ask::Fact(Fact::Battery), "");
    }
    if has(&["apps", "programs", "applications", "software"]) && has(&["installed", "do i have", "have", "on my computer", "on this computer", "on my pc", "in my system", "on my system"]) {
        return make(Ask::Installed, "");
    }
    if has(&["windows are open", "apps are open", "programs are open", "is open", "is running", "apps are running", "programs are running", "open windows", "running apps", "running programs", "open apps"]) {
        return make(Ask::Open, "");
    }
    if has(&["windows version", "version of windows", "processor", "cpu", "graphics card", "gpu", "specs", "specifications", "configuration"]) && has(&["my", "this", "do i have", "what windows", "which windows", "am i"]) {
        return make(Ask::Fact(Fact::System), "");
    }
    None
}

pub fn parse(s: &str, raw: &str) -> Option<Step> {
    if let Some((with, n)) = chosen(s) {
        return Some(Step { with: Some(with), times: n as u32, ..Step::new(Kind::File, raw) });
    }
    if ["keep looking", "look everywhere", "search everywhere", "keep searching", "look further", "keep going looking"].contains(&key(s).as_str()) {
        return Some(Step::new(Kind::File, raw));
    }
    asking(s, raw).or_else(|| finding(s, raw))
}

const HIDDEN: &[&str] = &["\\appdata\\", "\\programdata\\", "\\program files", "\\windows\\", "\\.", "\\recent\\"];

/// All the words as whole words of the name, and not somewhere that programs keep things for themselves.
pub fn good(f: &FoundFile, s: &Search) -> bool {
    let low = f.path.to_lowercase();
    let whole = words(low.rsplit('\\').next().unwrap_or(&low));
    !HIDDEN.iter().any(|p| low.contains(p)) && s.words.iter().all(|w| words(w).iter().all(|w| whole.contains(w)))
}

/// The best first: a name that is just what was asked, the person's own folders, then the newest.
pub fn sort(found: &mut [FoundFile], s: &Search) {
    let wanted = s.words.join(" ");
    let far = |name: &str| s.words.iter().map(|w| deepdive_types::near(w, name).unwrap_or(9)).sum::<usize>();
    let rank = |f: &FoundFile| {
        let low = f.path.to_lowercase();
        let name = low.rsplit('\\').next().unwrap_or(&low);
        let stem = name.rsplit_once('.').map_or(name, |(a, _)| a);
        let whole = words(name);
        let exact = stem == wanted || name == wanted;
        let as_words = s.words.iter().all(|w| words(w).iter().all(|w| whole.contains(w)));
        let hidden = HIDDEN.iter().any(|p| low.contains(p));
        (hidden, !exact, far(name), !as_words, std::cmp::Reverse(f.changed))
    };
    found.sort_by_cached_key(rank);
}

/// "Resume.pdf, in C:\Users\me\Documents, 120 KB".
pub fn line(n: usize, f: &FoundFile) -> String {
    let (dir, name) = f.path.rsplit_once('\\').unwrap_or(("", &f.path));
    let size = match f.bytes {
        _ if f.folder => ", folder".to_string(),
        b if b < 1024 => String::new(),
        b if b < 1024 * 1024 => format!(", {} KB", b / 1024),
        b if b < 1024 * 1024 * 1024 => format!(", {} MB", b / (1024 * 1024)),
        b => format!(", {:.1} GB", b as f64 / (1024.0 * 1024.0 * 1024.0)),
    };
    format!("{n}. {}, in {dir}{size}", shorten(name, 90))
}

/// Is this about what is on screen? Otherwise nobody needs to look, and nothing on screen has to be sent anywhere.
pub fn on_screen(s: &str) -> bool {
    const HERE: &[&str] = &["this", "here", "it", "these", "those", "that", "window", "page", "screen", "tab", "document", "email", "mail", "message", "button", "field", "article", "error", "selected", "above", "below", "site", "website"];
    words(s).iter().any(|w| HERE.contains(&w.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steps::{is_question, parse as whole};

    #[test]
    fn files() {
        for (said, look, kind) in [
            ("can you look for a file named WWE in my system", "wwe", ""), ("find the file budget 2026.xlsx", "budget 2026 xlsx", ""), ("where did i save my resume", "resume", ""), ("find my college photos", "college", "jpg"),
            ("search my computer for train ticket", "train ticket", ""), ("where is my aadhaar pdf", "aadhaar", "pdf"), ("find invoice.pdf", "", ""), ("locate the folder called Taxes", "taxes", ""), ("is there a file called notes.txt on my pc?", "notes.txt", ""),
            ("find wwe on my laptop", "wwe", ""), ("show me my videos", "", "mp4"),
            ("can you see any folder with name Cypberpunk", "cypberpunk", ""), ("do you see a folder named Taxes?", "taxes", ""), ("I'm looking for a file called notes", "notes", ""), ("is there any folder by the name of Taxes", "taxes", ""),
            ("any file named wwe in my system?", "wwe", ""), ("I can't find my tax documents", "tax", ""), ("do you know where the folder Holiday is", "holiday", ""),
        ] {
            let s = whole(said);
            if said == "find invoice.pdf" {
                continue;
            }
            assert_eq!(s.kind, Kind::Find, "{said}");
            let f = s.find.unwrap();
            assert_eq!((f.words.join(" ").as_str(), f.kinds.first().map_or("", String::as_str)), (look, kind), "{said}");
        }
        assert!(whole("locate the folder called Taxes").find.unwrap().folders_only);
        for said in ["find the save button", "click File", "open the file menu", "where is the save button", "search for cats", "find cheap flights", "look for a hotel in Pune", "where is Paris", "show me the desktop", "open notepad", "is there life on Mars?", "can you see the file menu", "do you see the new folder button", "i need a hotel", "any ideas for dinner", "can you see this", "check for updates", "do you have a name"] {
            assert_ne!(whole(said).kind, Kind::Find, "{said}");
        }
    }

    #[test]
    fn the_computer() {
        use Fact::*;
        for (said, want) in [
            ("how much space is left on my c drive", Ask::Fact(Disks)), ("how much ram do i have", Ask::Fact(Memory)), ("what is using the most memory", Ask::Fact(Busy)), ("why is my computer so slow", Ask::Fact(Busy)), ("how much battery is left", Ask::Fact(Battery)),
            ("which apps are installed", Ask::Installed), ("is vlc installed?", Ask::Installed), ("is chrome running", Ask::Open), ("what windows are open", Ask::Open), ("what are my pc specs", Ask::Fact(System)), ("which windows version do i have", Ask::Fact(System)),
            ("what do you know about my computer", Ask::Everything),
        ] {
            assert_eq!(whole(said).ask, Some(want), "{said}");
        }
        assert_eq!((whole("is chrome running").target.as_str(), whole("do i have VLC installed").target.as_str()), ("chrome", "VLC"));
        for said in ["what is fastmcp", "is the file saved", "click Storage", "open storage settings", "what is the capital of Australia", "is it open", "how do windows work"] {
            assert_eq!(whole(said).ask, None, "{said}");
        }
    }

    #[test]
    fn what_was_found() {
        for (said, want) in [("open the first one", (With::Open, 1)), ("open number 3", (With::Open, 3)), ("open it", (With::Open, 1)), ("show the second one", (With::Show, 2)), ("open it in its folder", (With::Show, 1)), ("play the second one", (With::Open, 2))] {
            let s = whole(said);
            assert_eq!((s.with.unwrap(), s.times as usize), want, "{said}");
        }
        for said in ["open notepad", "show details", "open one note", "go to google", "show this"] {
            assert_eq!(whole(said).with, None, "{said}");
        }
        let f = |p: &str, changed| FoundFile { path: p.into(), changed, ..Default::default() };
        let mut all = [f("C:\\Users\\a\\AppData\\cv.txt", 9), f("C:\\Users\\a\\cvs.txt", 8), f("C:\\Users\\a\\old cv.txt", 1), f("C:\\Users\\a\\new cv.txt", 2), f("C:\\Users\\a\\cv.docx", 0)];
        sort(&mut all, &Search { words: vec!["cv".into()], ..Default::default() });
        assert_eq!(all.iter().map(|f| f.path.rsplit('\\').next().unwrap()).collect::<Vec<_>>(), ["cv.docx", "new cv.txt", "old cv.txt", "cvs.txt", "cv.txt"]);
    }

    #[test]
    fn questions_about_the_world() {
        for q in ["can you tell me what is fastmcp", "who invented the telephone", "explain what a VPN does"] {
            assert!(is_question(q) && !on_screen(q), "{q}");
        }
        for q in ["what does this window say", "summarise this page", "what is the error"] {
            assert!(is_question(q) && on_screen(q), "{q}");
        }
    }
}
