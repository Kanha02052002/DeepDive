//! Turns a request into small steps without a model.
//!
//! A tiny model is poor at planning, so it never plans. Requests are split on plain connecting words, and each step
//! is one of a few fixed shapes. The model is only asked "which of these controls?" when the words do not settle it.

use crate::{everyday, know, web};
use crate::watch::{self, Cond};
use crate::words::{lead, tail, without_article};
use deepdive_types::{Click, Frame, Search, System};

const VERBS: &[&str] = &[
    "open", "launch", "start", "click", "press", "tap", "hit", "select", "choose", "check", "uncheck", "tick", "untick", "toggle", "turn",
    "enable", "disable", "type", "write", "enter", "search", "scroll", "go", "switch", "show", "expand", "close", "save", "wait", "zoom",
    "undo", "reload", "right click", "right-click", "double click", "double-click", "tell me when", "verify that", "make sure",
];
/// These start a new step after "and", but do not by themselves say that what follows is one step.
const ALSO: &[&str] = &[
    "google", "visit", "navigate", "browse", "look up", "look for", "find", "play", "pause", "mute", "unmute", "minimize", "minimise", "maximize", "maximise", "take me to", "take a screenshot",
    "set the volume", "set volume", "increase", "decrease", "lock", "replace the text", "replace the contents",
];
const POLITE: &[&str] = &["please", "can you", "could you", "now", "first", "finally"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Open,
    Keys,
    Scroll,
    Type,
    Press,
    /// Repeats the last scroll.
    Again,
    Wait,
    Switch,
    Undo,
    /// Waits until something is so.
    Until,
    /// Passes or fails, depending on whether something is so.
    Check,
    /// Opens a website, a search, a folder or a settings page.
    Web,
    /// Sound, music and the like, for the whole computer.
    System,
    /// Minimises, closes and so on.
    Frame,
    /// Looks for files on the disks.
    Find,
    /// Opens or shows a file that was found.
    File,
    /// Tells something about the computer itself.
    Know,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub kind: Kind,
    pub raw: String,
    /// App name, key name, or the words describing the control.
    pub target: String,
    /// The same words without a leading "turn on" and the like, tried second.
    pub other: String,
    pub text: String,
    pub keys: String,
    /// How often to press the keys, or how many actions to undo.
    pub times: u32,
    /// Positive is down.
    pub notches: i32,
    pub seconds: f32,
    /// How much of the last scroll to repeat.
    pub scale: f32,
    pub click: Click,
    /// These keys mean something else outside a web browser.
    pub browser: bool,
    /// Whether a box should end up ticked; `None` when it was not said.
    pub on: Option<bool>,
    /// Replace what the field holds instead of adding to it.
    pub replace: bool,
    pub cond: Option<Cond>,
    /// Starts with a word that says what to do. Without one it may be a whole task rather than one step.
    pub plain: bool,
    /// Made by a planning model, so its words may come from the screen and not from the person.
    pub planned: bool,
    /// The words name a place or an app ("go to", "open"), so a control that shares no word with them is not an answer.
    pub strict: bool,
    /// "Search for" and nothing about where.
    pub search: bool,
    pub system: Vec<(System, u32)>,
    pub frame: Option<Frame>,
    pub find: Option<Search>,
    pub ask: Option<know::Ask>,
    pub with: Option<know::With>,
    /// A place in a picture of the window, in thousandths, for a window whose controls cannot be read.
    pub spot: Option<(u32, u32)>,
    /// Types where the keyboard is, without knowing the field.
    pub here: bool,
}

impl Step {
    pub fn new(kind: Kind, raw: &str) -> Self {
        Self {
            kind,
            raw: raw.into(),
            target: String::new(),
            other: String::new(),
            text: String::new(),
            keys: String::new(),
            times: 1,
            notches: 0,
            seconds: 0.0,
            scale: 1.0,
            click: Click::Left,
            browser: false,
            on: None,
            replace: false,
            cond: None,
            plain: true,
            planned: false,
            strict: false,
            search: false,
            system: vec![],
            frame: None,
            find: None,
            ask: None,
            with: None,
            spot: None,
            here: false,
        }
    }
    pub fn press(raw: &str, target: &str) -> Self {
        Self { target: target.into(), ..Self::new(Kind::Press, raw) }
    }
    fn of_keys(raw: &str, target: &str, keys: &str) -> Self {
        Self { target: target.to_lowercase(), keys: keys.into(), ..Self::new(Kind::Keys, raw) }
    }
    pub fn name(&self) -> &'static str {
        match self.kind {
            Kind::Open => "open",
            Kind::Keys => "keys",
            Kind::Scroll | Kind::Again => "scroll",
            Kind::Type => "type",
            Kind::Press => "press",
            Kind::Wait => "wait",
            Kind::Switch => "switch",
            Kind::Undo => "undo",
            Kind::Until => "wait_until",
            Kind::Check => "check",
            Kind::Web => "web",
            Kind::System => "system",
            Kind::Frame => "window",
            Kind::Find => "find",
            Kind::File => "file",
            Kind::Know => "know",
        }
    }
}

/// Where each quoted part begins and ends. An apostrophe inside a word is not a quotation mark.
pub fn quoted(s: &str) -> Vec<(usize, usize)> {
    let (mut out, mut from) = (Vec::new(), 0);
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    while let Some((at, c)) = s[from..].char_indices().find(|(_, c)| matches!(c, '"' | '\u{201C}' | '\'')).map(|(i, c)| (from + i, c)) {
        let inner = at + c.len_utf8();
        let close = if c == '\u{201C}' { '\u{201D}' } else { c };
        // In 'don't stop' the first one is an apostrophe.
        let end = s[inner..].match_indices(close).map(|(i, _)| inner + i + close.len_utf8()).find(|end| c != '\'' || !word(s[*end..].chars().next()));
        from = inner;
        if let Some(end) = end {
            if c != '\'' || !word(s[..at].chars().next_back()) && !word(s[end..].chars().next()) {
                out.push((at, end));
                from = end;
            }
        }
    }
    out
}

pub fn unquote(s: &str) -> &str {
    let s = s.trim();
    match quoted(s).first() {
        Some(&(0, end)) if end == s.len() => {
            let first = s.chars().next().map_or(0, char::len_utf8);
            let last = s.chars().next_back().map_or(0, char::len_utf8);
            &s[first..s.len() - last]
        }
        _ => s,
    }
}

pub fn starts_step(s: &str) -> bool {
    lead(s, VERBS).is_some() || lead(s, ALSO).is_some()
}

/// Without "please" and the like in front, or a full stop at the end.
pub fn polite(raw: &str) -> &str {
    let mut s = raw.trim();
    while let Some((_, rest)) = lead(s, POLITE).filter(|(_, r)| !r.is_empty()) {
        s = rest.trim_start_matches([',', ' ']);
    }
    if !s.ends_with(['\'', '"', '\u{201D}']) {
        s = s.trim_end_matches(['.', '!']);
    }
    s
}

/// Splits into steps; text inside quotes is never split. Empty when all of it was taken back again.
pub fn split(request: &str) -> Vec<String> {
    crate::sense::settle(request).unwrap_or_default()
}

/// "Ctrl + Shift + S" to "ctrl+shift+s"; `None` when it is not the name of a key.
pub fn key_name(name: &str) -> Option<String> {
    let name = name.trim().to_lowercase();
    let name = tail(&name, &["key"]).map_or(name.as_str(), |(r, _)| r);
    // "Control s" is what people say, and what they type when they write it as they say it.
    let spoken = lead(name, &["ctrl", "control", "alt", "shift"]).is_some();
    let parts: Vec<&str> = if spoken { name.split(['+', ' ']).filter(|p| !p.is_empty()).collect() } else { name.split('+').map(str::trim).collect() };
    let joined;
    let parts = match parts[..] {
        [ref mods @ .., "page", way @ ("up" | "down")] => {
            joined = format!("page {way}");
            mods.iter().copied().chain([joined.as_str()]).collect()
        }
        _ => parts,
    };
    let (key, mods) = parts.split_last()?;
    let mut has = [false; 3];
    for m in mods {
        has[match *m {
            "ctrl" | "control" => 0,
            "alt" => 1,
            "shift" => 2,
            _ => return None,
        }] = true;
    }
    let function = key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=12).contains(&n));
    let key = match *key {
        "enter" | "return" => "enter",
        "escape" | "esc" => "esc",
        "page up" | "pageup" | "pgup" => "pageup",
        "page down" | "pagedown" | "pgdn" => "pagedown",
        "delete" | "del" => "delete",
        k @ ("tab" | "backspace" | "space" | "up" | "down" | "left" | "right" | "home" | "end") => k,
        k if function => k,
        k @ ("plus" | "minus") if !mods.is_empty() => k,
        k if !mods.is_empty() && k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => k,
        _ => return None,
    };
    let mut out = String::new();
    for (on, m) in has.iter().zip(["ctrl+", "alt+", "shift+"]) {
        if *on {
            out += m;
        }
    }
    Some(out + key)
}

/// Removes any of these words from the front, for phrases with several optional openings.
fn drop<'a>(s: &'a str, options: &[&'static str]) -> &'a str {
    lead(s, options).map_or(s, |(_, r)| r)
}

/// "7", "seven", "thirty five".
pub fn number(word: &str) -> Option<u32> {
    const NAMES: &[&str] = &[
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen",
    ];
    const TENS: &[&str] = &["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    let w = word.trim().to_ascii_lowercase().replace('-', " ");
    let ten = |w: &str| TENS.iter().position(|n| *n == w).map(|n| n as u32 * 10 + 20);
    match w.as_str() {
        "a" | "an" => Some(1),
        "hundred" | "a hundred" | "one hundred" => Some(100),
        _ => NAMES.iter().position(|n| *n == w).map(|n| n as u32).or_else(|| ten(&w)).or_else(|| w.parse().ok()).or_else(|| {
            let (tens, one) = w.split_once(' ')?;
            Some(ten(tens)? + NAMES[1..10].iter().position(|n| *n == one)? as u32 + 1)
        }),
    }
}

/// "a number and a unit of time" to seconds.
pub fn seconds(s: &str) -> Option<f32> {
    let s = s.trim().to_ascii_lowercase();
    let at = s.find(|c: char| c.is_alphabetic() && !s.starts_with(|c: char| c.is_alphabetic())).or_else(|| s.find(' ')).unwrap_or(s.len());
    let (n, unit) = (s[..at].trim(), s[at..].trim());
    let n = n.parse::<f32>().ok().or_else(|| number(n).map(|n| n as f32)).filter(|n| n.is_finite() && *n >= 0.0)?;
    Some(n * match unit {
        "" | "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
        "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
        "h" | "hour" | "hours" => 3600.0,
        _ => return None,
    })
}

/// "undo that", "undo the last three things".
fn undo(s: &str) -> Option<u32> {
    if ["put it back", "put that back", "take that back", "take it back", "change it back", "change that back", "revert that", "revert it"].iter().any(|w| s.eq_ignore_ascii_case(w)) {
        return Some(1);
    }
    let rest = drop(lead(s, &["undo"])?.1, &["the", "my", "your"]);
    if rest.is_empty() || ["that", "it", "this", "last thing", "last step", "last action", "last change", "last one", "typing", "what you did", "what you just did"].iter().any(|w| rest.eq_ignore_ascii_case(w)) {
        return Some(1);
    }
    let (rest, _) = tail(drop(rest, &["last"]), &["things", "steps", "actions", "changes", "thing", "step"])?;
    number(rest).filter(|n| *n > 0)
}

/// Whole phrases that are one shortcut.
fn instant(s: &str, raw: &str) -> Option<Step> {
    let is = |options: &[&str]| options.iter().any(|o| s.eq_ignore_ascii_case(o));
    let tab = drop(drop(s, &["go to", "switch to"]), &["the"]);
    let keys = |k: &str, browser| Some(Step { browser, ..Step::of_keys(raw, s, k) });
    if tab.eq_ignore_ascii_case("next tab") {
        return keys("ctrl+tab", false);
    }
    if tab.eq_ignore_ascii_case("previous tab") {
        return keys("ctrl+shift+tab", false);
    }
    if is(&["zoom in"]) {
        return keys("ctrl+plus", false);
    }
    if is(&["zoom out"]) {
        return keys("ctrl+minus", false);
    }
    if is(&["select all", "select everything", "select all of it", "select all the text"]) {
        return keys("ctrl+a", false);
    }
    if is(&["go back"]) {
        return keys("alt+left", true);
    }
    if is(&["go forward"]) {
        return keys("alt+right", true);
    }
    if let Some((_, rest)) = lead(s, &["reload", "refresh"]) {
        if ["", "page", "the page", "this page", "this", "the"].iter().any(|w| rest.eq_ignore_ascii_case(w)) {
            return keys("f5", true);
        }
    }
    if drop(drop(s, &["open"]), &["a"]).eq_ignore_ascii_case("new tab") {
        return keys("ctrl+t", true);
    }
    if is(&["find on the page", "find in the page", "find on this page", "find in this page"]) {
        return keys("ctrl+f", true);
    }
    if let Some(n) = undo(s) {
        return Some(Step { times: n, ..Step::new(Kind::Undo, raw) });
    }
    let page = |down: bool, n: u32| Some(Step { times: n.clamp(1, 20), ..Step::of_keys(raw, s, if down { "pagedown" } else { "pageup" }) });
    if is(&["page up"]) {
        return page(false, 1);
    }
    if is(&["page down"]) {
        return page(true, 1);
    }
    if let Some((way, rest)) = lead(s, &["scroll", "go"]).and_then(|(_, r)| lead(r, &["up", "down"])) {
        if let Some(n) = tail(rest, &["pages", "page"]).and_then(|(n, _)| number(n)) {
            return page(way == "down", n);
        }
    }
    if is(&["again", "once more", "keep going", "more"]) {
        return Some(Step::new(Kind::Again, raw));
    }
    if is(&["a little more", "a bit more"]) {
        return Some(Step { scale: 0.5, ..Step::new(Kind::Again, raw) });
    }
    if let Some((_, rest)) = lead(s, &["wait"]) {
        let rest = drop(rest, &["for"]);
        if let Some(t) = if rest.is_empty() { Some(1.0) } else { seconds(rest) } {
            return Some(Step { seconds: t.min(3600.0), ..Step::new(Kind::Wait, raw) });
        }
    }
    if let Some((_, rest)) = lead(s, &["switch to"]).filter(|(_, r)| !r.is_empty()) {
        let rest = drop(rest, &["the"]);
        return Some(Step { target: unquote(tail(rest, &["window"]).map_or(rest, |(r, _)| r)).into(), ..Step::new(Kind::Switch, raw) });
    }
    None
}

/// Requests that wait for or check something, and how long they may take.
fn watching(s: &str, raw: &str) -> Option<Step> {
    let make = |kind, rest: &str| {
        let (rest, limit) = watch::time_limit(rest);
        Some(Step { cond: Some(watch::parse(rest)?), seconds: limit.unwrap_or(0.0), ..Step::new(kind, raw) })
    };
    if let Some((_, rest)) = lead(s, &["wait until", "wait till", "wait for", "tell me when", "tell me once", "let me know when", "let me know once", "notify me when"]) {
        return make(Kind::Until, rest);
    }
    let (_, rest) = lead(s, &["check that", "check whether", "check if", "verify that", "verify", "make sure that", "make sure", "assert that", "assert", "confirm that"])?;
    make(Kind::Check, rest)
}

/// Is this one that should run by itself while the person goes on with something else?
pub fn runs_aside(s: &str) -> bool {
    lead(s, &["tell me when", "tell me once", "let me know when", "let me know once", "notify me when"]).is_some()
}

/// "Replace the text in Name with hi".
fn replacing(s: &str, raw: &str) -> Option<Step> {
    if let Some((_, rest)) = lead(s, &["clear the text in"]).filter(|(_, r)| !r.is_empty()) {
        return Some(Step { target: unquote(rest).into(), replace: true, ..Step::new(Kind::Type, raw) });
    }
    let (_, rest) = lead(s, &["replace", "change"])?;
    let (_, rest) = lead(drop(rest, &["the"]), &["text", "contents", "content"])?;
    let rest = drop(drop(rest, &["in", "of"]), &["the"]);
    let place = quoted(rest).first().filter(|q| q.0 == 0).map_or(0, |q| q.1);
    let (at, len) = [" with ", " to "].iter().filter_map(|w| rest[place..].find(w).map(|i| (place + i, w.len()))).min()?;
    Some(Step { target: unquote(&rest[..at]).into(), text: unquote(&rest[at + len..]).into(), replace: true, ..Step::new(Kind::Type, raw) }).filter(|s| !s.text.is_empty())
}

pub fn parse(raw: &str) -> Step {
    let mut s = polite(raw);
    if let Some(step) = instant(s, raw).or_else(|| watching(s, raw)).or_else(|| everyday::parse(s, raw)).or_else(|| know::parse(s, raw)).or_else(|| web::parse(s)) {
        return step;
    }
    let of = |kind| Step::new(kind, raw);
    if let Some((_, rest)) = lead(s, &["open", "launch", "start"]).filter(|(_, r)| !r.is_empty()) {
        let name = drop(rest, &["the"]);
        let name = tail(name, &["app"]).map_or(name, |(r, _)| r);
        // "open the File menu" is a control on screen, not an app.
        if tail(name, &["menu", "tab", "link", "button", "folder", "file", "settings page"]).is_none() {
            return Step { target: unquote(name).into(), ..of(Kind::Open) };
        }
    }
    if let Some((way, rest)) = lead(s, &["scroll"]).and_then(|(_, r)| lead(drop(r, &["back"]), &["up", "down"])) {
        let n = rest.split_whitespace().next().and_then(number).map_or(3, |n| n.clamp(1, 30) as i32);
        return Step { notches: if way == "down" { n } else { -n }, ..of(Kind::Scroll) };
    }
    if let Some((_, rest)) = lead(s, &["press", "hit"]) {
        if let Some(keys) = key_name(rest) {
            return Step::of_keys(raw, tail(rest, &["key"]).map_or(rest, |(r, _)| r), &keys);
        }
        // "Press f5 to refresh it"
        if let Some((name, keys)) = rest.split_once(" to ").and_then(|(k, _)| Some((k, key_name(k)?))) {
            return Step::of_keys(raw, tail(name, &["key"]).map_or(name, |(r, _)| r), &keys);
        }
    }
    // "Ctrl+S" by itself can only be a shortcut.
    if let Some(keys) = key_name(s).filter(|k| k.contains('+')) {
        return Step::of_keys(raw, s, &keys);
    }
    if let Some(step) = replacing(s, raw) {
        return step;
    }
    if let Some((_, rest)) = lead(s, &["search"]).filter(|(_, r)| !r.is_empty()) {
        return Step { target: "search".into(), text: unquote(drop(drop(rest, &["this page", "this site", "this website", "this shop", "this store", "the page", "the site", "the shop"]), &["for"])).into(), search: true, ..of(Kind::Type) };
    }
    if let Some((verb, rest)) = lead(s, &["type", "write", "enter"]).filter(|(_, r)| !r.is_empty()) {
        // Quoted text settles where the text ends; otherwise use the last "in(to)".
        if let Some(&(0, end)) = quoted(rest).first() {
            let place = drop(drop(rest[end..].trim(), &["into", "in", "to"]), &["the"]);
            return Step { target: place.into(), text: unquote(&rest[..end]).into(), ..of(Kind::Type) };
        }
        let cut = (1..rest.len()).rev().filter(|i| rest.is_char_boundary(*i) && rest[..*i].ends_with(char::is_whitespace)).find_map(|i| {
            let (_, place) = lead(&rest[i..], &["into", "in"])?;
            let place = drop(place, &["the"]);
            (!place.is_empty() && !rest[..i].trim().is_empty()).then(|| (rest[..i].trim(), place))
        });
        let (text, place) = cut.unwrap_or((rest, ""));
        // "write a poem" may mean the words "a poem"; with a model that can plan, it means a poem.
        let plain = verb != "write" || lead(rest, &["a", "an", "the", "me", "some", "to"]).is_none();
        return Step { target: place.into(), text: text.into(), plain, ..of(Kind::Type) };
    }
    let mut step = of(Kind::Press);
    step.strict = lead(s, web::TRAVEL).is_some() || lead(s, &["go", "play", "watch", "find", "look for", "search"]).is_some();
    if let Some((verb, rest)) = lead(s, &["right click", "right-click", "double click", "double-click"]) {
        step.click = if verb.starts_with('r') { Click::Right } else { Click::Double };
        s = drop(drop(rest, &["on"]), &["the"]);
    } else if let Some((_, rest)) = lead(s, &["click", "press", "tap", "hit", "select", "choose", "open", "show"]).filter(|(_, r)| !r.is_empty()) {
        s = drop(drop(rest, &["on"]), &["the"]);
    } else {
        step.plain = lead(s, VERBS).is_some();
        let (on, rest) = match lead(s, &["check", "tick", "enable", "turn on", "switch on", "uncheck", "untick", "disable", "turn off", "switch off", "toggle", "expand"]) {
            Some(("check" | "tick" | "enable" | "turn on" | "switch on", r)) => (Some(true), r),
            Some(("toggle" | "expand", r)) => (None, r),
            Some((_, r)) => (Some(false), r),
            None => match lead(s, &["turn", "switch"]).and_then(|(_, r)| tail(r, &["on", "off"])) {
                Some((r, way)) => (Some(way == "on"), r),
                None => (None, ""),
            },
        };
        if !rest.is_empty() {
            step.on = on;
            step.other = unquote(without_article(rest)).into();
        }
    }
    step.target = unquote(s).into();
    step
}

/// Does this ask for an answer rather than an action?
pub fn is_question(s: &str) -> bool {
    let mut s = s.trim();
    while let Some((_, rest)) = lead(s, &["please", "can you", "could you", "now", "so", "and"]).filter(|(_, r)| !r.is_empty()) {
        s = rest;
    }
    if lead(s, &["what", "what's", "whats", "why", "how", "which", "where", "where's", "who", "when", "explain", "describe", "summarise", "summarize", "is", "are", "does", "do i", "did", "tell me about", "tell me what", "tell me how", "tell me why"]).is_some() {
        return true;
    }
    s.ends_with('?') && lead(s, VERBS).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits() {
        for (request, want) in [
            ("open notepad and type hello then press enter", vec!["open notepad", "type hello", "press enter"]),
            ("type \"save and close; then go\" in Notes", vec!["type \"save and close; then go\" in Notes"]),
            ("click Terms and Conditions", vec!["click Terms and Conditions"]),
            ("type don't worry and press tab", vec!["type don't worry", "press tab"]),
            ("open Paint, click Bold; scroll down\nwait", vec!["open Paint", "click Bold", "scroll down", "wait"]),
            ("click Save, and then, please close it", vec!["click Save", "please close it"]),
            ("click Save and tell me when the export finishes", vec!["click Save", "tell me when the export finishes"]),
            ("  ", vec![]),
            ("type \u{201C}a then b\u{201D} then press tab", vec!["type \u{201C}a then b\u{201D}", "press tab"]),
        ] {
            assert_eq!(split(request), want, "{request}");
        }
    }

    #[test]
    fn parses() {
        use Kind::*;
        for (raw, kind, target, text) in [
            ("open Notepad", Open, "Notepad", ""),
            ("open the File menu", Press, "File menu", ""),
            ("click the Save button", Press, "Save button", ""),
            ("type \"a in b\" into the Title field", Type, "Title field", "a in b"),
            ("type hello in Search", Type, "Search", "hello"),
            ("search for red shoes", Type, "search", "red shoes"),
            ("type hello world", Type, "", "hello world"),
            ("please type 'hi' in the Name", Type, "Name", "hi"),
            ("type café in brackets in Title", Type, "Title", "café in brackets"),
            ("start the calculator app.", Open, "calculator", ""),
            ("switch to the Inbox window", Switch, "Inbox", ""),
            ("click \"Save\" button", Press, "\"Save\" button", ""),
        ] {
            let s = parse(raw);
            assert_eq!((s.kind, s.target.as_str(), s.text.as_str()), (kind, target, text), "{raw}");
        }
    }

    #[test]
    fn keys_and_counts() {
        assert_eq!(parse("press ctrl+s").keys, "ctrl+s");
        assert_eq!(parse("press Shift + Control + S").keys, "ctrl+shift+s");
        assert_eq!(parse("press Enter").keys, "enter");
        assert_eq!(parse("press the enter").kind, Kind::Press);
        assert_eq!(parse("press f12").keys, "f12");
        for not_a_key in ["press Save", "press win+r", "press f13", "press s", "press f012x"] {
            assert_eq!(parse(not_a_key).kind, Kind::Press, "{not_a_key}");
        }
        assert_eq!(parse("scroll down 5").notches, 5);
        assert_eq!(parse("scroll up").notches, -3);
        let s = parse("scroll up two pages");
        assert_eq!((s.keys.as_str(), s.times), ("pageup", 2));
        assert_eq!(parse("wait 0.5 seconds").seconds, 0.5);
        assert_eq!(parse("wait").seconds, 1.0);
        assert_eq!(parse("wait for two minutes").seconds, 120.0);
        assert!(parse("go back").browser && parse("refresh the page").browser);
        assert_eq!(parse("a little more").scale, 0.5);
        for (raw, n) in [("undo that", 1), ("Undo", 1), ("undo the last three things", 3), ("undo the last thing", 1), ("undo last 12 steps", 12)] {
            let s = parse(raw);
            assert_eq!((s.kind, s.times), (Kind::Undo, n), "{raw}");
        }
        assert_eq!(parse("undo every edit I made").kind, Kind::Press);
    }

    #[test]
    fn ticks_and_whole_tasks() {
        let s = parse("turn on the Dark theme");
        assert_eq!((s.on, s.other.as_str(), s.plain), (Some(true), "Dark theme", true));
        assert_eq!(parse("uncheck Spell check").on, Some(false));
        assert_eq!(parse("turn the grid off").on, Some(false));
        assert!(!parse("make the background black").plain);
        assert!(!parse("write a poem").plain);
        assert!(parse("write hello").plain);
        for q in ["what does this window do?", "what's this", "how do I export as PDF?", "Is anything unsaved?", "can you explain this window"] {
            assert!(is_question(q), "{q}");
        }
        for not in ["can you click Save?", "click Save", "make it black", "open what's new", "check whether Save is enabled"] {
            assert!(!is_question(not), "{not}");
        }
    }

    #[test]
    fn nothing_makes_it_panic() {
        for s in ["", " ", "\"", "'", "type ", "type \"", "open", "é", "press +", "press ctrl+", "turn on", "wait for", "undo the last", "scroll", ";;", ", then", "\u{201D}", "type é in ", "search", "check that", "wait 1e40", "wait nan"] {
            for p in split(s) {
                parse(&p);
            }
            parse(s);
            is_question(s);
        }
    }
}
