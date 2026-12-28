//! What is offered under the text box while someone types. Everything here is worked out on this computer; no model sees it.

use crate::story::{Act, Row};
use crate::text::clean;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitKind {
    App,
    File,
    Folder,
}

/// An app or a file whose name fits what is being typed.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub kind: HitKind,
    pub name: String,
    /// For example "Documents".
    pub place: String,
    pub path: String,
    /// It may be opened; otherwise it is only shown in its folder.
    pub open: bool,
}

/// Things people ask of a computer, each understood without a model. The words after the bar also find them.
pub const QUICK: &[(&str, &str)] = &[
    ("How much disk space is left", "storage free drive"),
    ("What is using the most memory", "ram slow"),
    ("How much battery is left", "power charge"),
    ("Which apps are installed", "programs software"),
    ("Take a screenshot", "snip capture picture"),
    ("Turn the volume up", "sound louder"),
    ("Turn the volume down", "sound quieter"),
    ("Mute the sound", "volume off silent"),
    ("Unmute the sound", "volume on"),
    ("Pause the music", "play media song video"),
    ("Play the next song", "music skip track"),
    ("Show the desktop", "minimise minimize everything"),
    ("Lock the computer", "pc screen"),
    ("Open Downloads", "folder"),
    ("Open Documents", "folder"),
    ("Open Pictures", "folder photos"),
    ("Open Wi-Fi settings", "wifi internet network"),
    ("Open Bluetooth settings", "headphones"),
    ("Open night light settings", "blue eyes"),
    ("Open display settings", "brightness screen resolution"),
    ("Open Windows Update settings", "updates"),
];

/// Someone who begins with one of these is saying what to do, not naming a file.
const VERBS: &[&str] = &[
    "open", "launch", "start", "close", "click", "press", "tap", "type", "write", "save", "scroll", "go", "switch", "show", "find", "search", "google", "turn", "set", "play", "pause", "stop", "mute",
    "undo", "select", "choose", "check", "minimize", "minimise", "maximize", "maximise", "what", "what's", "why", "how", "who", "when", "where", "which", "is", "are", "tell", "explain", "send",
    "delete", "copy", "paste", "move", "rename", "wait", "read", "look", "make", "create", "visit", "reply",
];
const QUESTIONS: &[&str] = &["what", "what's", "why", "how", "who", "when", "where", "which", "is", "are", "tell", "explain"];

/// Every typed part begins a word of the name.
pub fn fits(name: &str, parts: &[String]) -> bool {
    let name = name.to_lowercase();
    let starts = |p: &str| name.match_indices(p).any(|(i, _)| i == 0 || !name[..i].ends_with(char::is_alphanumeric));
    !parts.is_empty() && parts.iter().all(|p| starts(p))
}

pub fn parts(typed: &str) -> Vec<String> {
    typed.to_lowercase().split_whitespace().map(|w| w.trim_matches(['"', ',', '?', '!']).to_string()).filter(|w| !w.is_empty()).collect()
}

fn quick(i: usize) -> Row {
    let name = QUICK[i].0;
    let end = if name.starts_with("How") || name.starts_with("Wh") { "Answer" } else { "Do it" };
    Row { name: name.into(), place: "Your computer".into(), end, act: Act::Run(name.into()) }
}

fn hit(h: &Hit) -> Row {
    let name = clean(&h.name).replace('\n', " ");
    let act = match h.kind {
        HitKind::App => Act::App(h.name.clone()),
        HitKind::File => Act::File { path: h.path.clone(), show: !h.open },
        HitKind::Folder => Act::File { path: h.path.clone(), show: false },
    };
    Row { name, place: clean(&h.place), end: if h.kind != HitKind::File || h.open { "Open" } else { "Show in folder" }, act }
}

/// Only what to look for: "can you search on google for red shoes" is "red shoes".
fn sought(typed: &str) -> &str {
    let after = |s: &'static str, t: &str| -> Option<usize> {
        let head = t.get(..s.len())?;
        (head.eq_ignore_ascii_case(s) && t[s.len()..].starts_with([' ', ','])).then_some(s.len())
    };
    let strip = |t: &mut &str, all: &[&'static str]| {
        let mut any = false;
        while let Some(n) = all.iter().find_map(|s| after(s, t)) {
            *t = t[n..].trim_start_matches([' ', ',']);
            any = true;
        }
        any
    };
    let mut rest = typed.trim();
    strip(&mut rest, &["please", "can you", "could you", "would you", "will you", "hey", "ok", "okay", "just", "i want you to"]);
    if !strip(&mut rest, &["search", "google", "look up"]) {
        return typed;
    }
    strip(&mut rest, &["on google", "in google", "google", "the web", "the internet", "online"]);
    strip(&mut rest, &["for"]);
    for end in [" on google", " in google", " online", " on the web", " please", " for me"] {
        if let Some(at) = rest.len().checked_sub(end.len()).filter(|at| rest.get(*at..).is_some_and(|e| e.eq_ignore_ascii_case(end))) {
            rest = &rest[..at];
        }
    }
    if rest.is_empty() { typed } else { rest }
}

pub fn suggest(typed: &str, hits: &[Hit], recent: &[String]) -> Vec<Row> {
    let typed = typed.trim();
    let parts = parts(typed);
    if parts.is_empty() {
        let again = recent.iter().take(2).map(|r| Row { name: r.clone(), place: "Asked before".into(), end: "Again", act: Act::Run(r.clone()) });
        return again.chain((0..QUICK.len()).filter(|i| !recent.iter().any(|r| r == QUICK[*i].0)).map(quick)).take(3).collect();
    }
    let verb = VERBS.contains(&parts[0].as_str());
    let whole = verb || parts.len() > 2;
    let question = QUESTIONS.contains(&parts[0].as_str());
    let does = Row {
        name: typed.into(), place: if question { "" } else { "DeepDive works out the steps" }.into(),
        end: if question { "Ask" } else { "Do it" }, act: Act::Run(typed.into()),
    };
    let known = (0..QUICK.len()).filter(|&i| fits(QUICK[i].0, &parts) || fits(&format!("{} {}", QUICK[i].0, QUICK[i].1), &parts)).map(quick);
    let apps = hits.iter().filter(|h| h.kind == HitKind::App).map(hit).take(2);
    let files = hits.iter().filter(|h| h.kind != HitKind::App).map(hit);
    let found: Vec<Row> = apps.chain(known.take(2)).chain(files).filter(|r| !r.name.eq_ignore_ascii_case(typed) || !whole).take(if whole { 3 } else { 4 }).collect();
    let search = Row { name: format!("Search Google for {}", sought(typed)), place: String::new(), end: "Search", act: Act::Run(format!("google {}", sought(typed))) };
    let mut out = Vec::new();
    if whole {
        out.push(does);
        out.extend(found);
    } else {
        let none = found.is_empty();
        out.extend(found);
        out.insert(if none { 0 } else { out.len() }, does);
        out.push(Row { name: format!("Ask about {typed}"), place: String::new(), end: "Ask", act: Act::Run(format!("tell me about {typed}")) });
    }
    out.truncate(5); // the search is always there, so that nobody who counts on it gets something else
    if parts[0] != "google" && parts[0] != "search" {
        out.push(search);
    }
    out
}

/// "Which one do you mean: "A" or "B"?" as its names.
pub fn choices(reply: &str) -> Option<Vec<String>> {
    let list = reply.trim().strip_prefix("Which one do you mean: \"")?.strip_suffix("\"?")?;
    let names: Vec<String> = list.split("\" or \"").map(|n| clean(n).replace(['"', '\n'], " ")).collect();
    (2..=9).contains(&names.len()).then_some(names)
}

pub fn choice(i: usize, name: &str) -> Row {
    // A name that was cut short cannot be looked up again, but its place in the list can.
    let act = if name.ends_with('…') || name.ends_with("...") { Act::Run(format!("number {}", i + 1)) } else { Act::App(name.into()) };
    Row { name: name.into(), place: "App".into(), end: "Open", act }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(typed: &str, hits: &[Hit]) -> Vec<String> {
        suggest(typed, hits, &[]).into_iter().map(|r| r.name).collect()
    }

    #[test]
    fn what_is_offered() {
        let file = |name: &str, open| Hit { kind: HitKind::File, name: name.into(), place: "Documents".into(), path: format!("C:\\{name}"), open };
        let app = Hit { kind: HitKind::App, name: "Calculator".into(), place: "App".into(), path: String::new(), open: true };
        assert_eq!(names("calc", &[app]), ["Calculator", "calc", "Ask about calc", "Search Google for calc"]);
        let hits = [file("WWE list.pdf", true), file("WWE 2K25.torrent", false)];
        let r = suggest("wwe", &hits, &[]);
        assert_eq!((r[0].end, r[1].end), ("Open", "Show in folder"));
        assert_eq!(r[1].act, Act::File { path: "C:\\WWE 2K25.torrent".into(), show: true });
        // Someone who says what to do gets exactly that on Enter, whatever files there are.
        for said in ["save", "close notepad", "open wwe", "find the invoice from december"] {
            assert_eq!(suggest(said, &hits, &[])[0].act, Act::Run(said.into()), "{said}");
        }
        assert_eq!(names("zebra", &[])[0], "zebra", "with nothing found, Enter still does what was typed");
        assert_eq!(names("disk sp", &[])[0], "How much disk space is left");
        assert_eq!(names("", &[]).len(), 3);
        assert_eq!(suggest("  ", &[], &["Open Paint".into()])[0].act, Act::Run("Open Paint".into()));
        assert!((0..40).all(|n| suggest(&"wwe ".repeat(n), &hits, &[]).len() <= 6));
    }

    #[test]
    fn names_fit_from_the_start_of_a_word() {
        let f = |n: &str, t: &str| fits(n, &parts(t));
        assert!(f("My WWE-list.pdf", "wwe li") && f("Übersicht.pdf", "über") && f("a_b.txt", "b"));
        assert!(!f("Newwe.pdf", "wwe") && !f("list.pdf", "") && !f("été.pdf", "té"));
    }

    #[test]
    fn a_question_back_becomes_a_list() {
        assert_eq!(choices("Which one do you mean: \"Studio One\" or \"Studio Two\"?").unwrap(), ["Studio One", "Studio Two"]);
        assert_eq!(choices("Which one do you mean: \"Studio One\"?"), None);
        assert_eq!(choices("The window asks: Which one do you mean: \"A\" or \"B\"?"), None);
        assert_eq!(choice(1, "A very long…").act, Act::Run("number 2".into()));
    }

    #[test]
    fn only_the_words_are_looked_for() {
        for (typed, want) in [
            ("can you search on google for red shoes", "red shoes"), ("search google for cats please", "cats"), ("google cats", "cats"), ("search for cats on google", "cats"), ("Could you, please look up fastmcp for me", "fastmcp"),
            ("calc", "calc"), ("search", "search"), ("can you", "can you"), ("googleplex", "googleplex"), ("research papers", "research papers"), ("search for é", "é"),
        ] {
            assert_eq!(sought(typed), want, "{typed}");
        }
    }
}
