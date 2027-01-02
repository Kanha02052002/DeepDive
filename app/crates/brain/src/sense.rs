//! How people say things: politeness and fillers around a request, saying stop, "don't", and changing one's mind halfway.
//! All of it is plain matching, and typed text is never touched: what someone wants written is written as they said it.

use crate::steps::{parse, polite, quoted, starts_step, Kind};
use crate::words::{key, lead, tail, words};

const FILLERS: &[&str] = &[
    "um", "uh", "uhm", "er", "erm", "hmm", "hey", "hi", "hello", "ok", "okay", "alright", "all right", "so", "well", "oops", "oh", "ah", "yeah", "please", "just", "now",
    "go ahead and", "go on and", "i want you to", "i need you to", "i would like you to", "i'd like you to", "can you", "could you", "would you", "will you", "can", "don't forget to", "do not forget to",
];
const MIND: &[&str] = &["would you mind", "do you mind", "you mind"];
const TAILS: &[&str] = &["for me", "please", "thanks a lot", "thanks", "thank you so much", "thank you", "will you", "would you", "if you can", "if you could", "instead", "right now"];
const IFS: &[&str] = &["if yes", "if so", "if found", "if it exists", "if it does", "if there is one", "if there is", "if it is there", "if you find it", "if you find one", "if you find any", "if you found it", "if available", "if present"];
const DONT: &[&str] = &["please don't", "please do not", "don't", "don\u{2019}t", "dont", "do not", "never", "there's no need to", "there is no need to", "theres no need to", "no need to", "you don't have to", "you don't need to", "you dont need to", "you dont have to", "you needn't", "you need not", "don't bother to",
    "i don't want you to", "i dont want you to", "i do not want you to", "i don't want to", "i don't need you to", "i don't need to", "i'd rather not", "i would rather not", "i'd rather you didn't", "i'd rather you did not", "please avoid", "avoid", "hold off on", "refrain from", "it's better not to", "better not", "you shouldn't", "you should not",
    "there's no point in", "no longer need to",
];
/// Words that take back what was just said.
const CHANGE: &[&str] = &["no", "nope", "actually", "i mean", "i meant", "sorry", "or rather", "rather", "make that", "wait", "scratch that", "on second thought", "on second thoughts", "change that to", "change it to", "no no"];
/// The ones that do so without a comma before them.
const PLAINLY: &[&str] = &["i mean", "i meant", "or rather", "no wait", "wait no", "actually no"];

/// How one part of a request goes on from the part before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Next,
    And,
    /// The verb may be left out: "click Bold followed by Italic".
    Same,
    /// This is what not to do.
    Not,
    /// This replaces the part before.
    Instead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    All,
    /// "Don't do that": the work the person is watching, not what goes on behind it.
    This,
}

/// Is this step about words to write, or words to look for?
fn writes(part: &str) -> bool {
    lead(polite(part), &["type", "write", "enter", "replace the text", "replace the contents"]).is_some_and(|(v, r)| !r.is_empty() || v != "enter")
}
fn seeks(part: &str) -> bool {
    lead(polite(part), &["search", "google", "look up", "look for", "find", "play"]).is_some()
}

/// More words that begin a step, but only where nothing is being written or looked for: "copy this and paste it".
fn starts_loose(s: &str) -> bool {
    lead(s, &["copy", "paste", "cut", "redo", "run", "fire up", "bring up", "hide", "send it", "delete it", "make it", "make this", "skip the", "skip this", "pause the", "clear the", "empty the", "put", "activate", "set the", "fill in", "exit", "quit", "jump to", "underline it"]).is_some()
}

/// What follows "don't", when it is something to do or nothing at all.
fn negated(s: &str) -> Option<&str> {
    let rest = lead(s, DONT)?.1.trim_start_matches([',', ' ']);
    let bare = ["", "do that", "do it", "do anything"].iter().any(|w| key(rest) == *w);
    (bare || starts_step(rest)).then_some(if bare { "" } else { rest })
}

/// Does it begin with "don't", whatever comes after?
pub fn forbids(s: &str) -> bool {
    lead(polite(s), DONT).is_some()
}

/// What is left after "no, I meant" and the like. `free` when nothing but the start of the words or a comma is before it.
pub fn change(s: &str, free: bool) -> Option<&str> {
    if !free && lead(s, PLAINLY).is_none() && !lead(s, &["actually"]).is_some_and(|(_, r)| starts_step(r)) {
        return None;
    }
    let (mut rest, mut any) = (s, false);
    // "Hmm, no": only thinking aloud, unless something is taken back after it.
    while let Some((_, r)) = lead(rest, &["hmm", "um", "uh", "oh", "oops", "ah", "well"]) {
        rest = r.trim_start_matches([',', '.', '!', ' ']);
    }
    while let Some((word, more)) = lead(rest, CHANGE) {
        let comma = more.starts_with(',');
        let more = more.trim_start_matches([',', '.', '!', ' ']);
        // "Wait 3 seconds" is a step of its own, and "sorry" alone takes nothing back.
        if word == "wait" && !comma && lead(more, CHANGE).is_none() && (!any || crate::steps::seconds(more).is_some() || !starts_step(more) && more.is_empty()) || word == "sorry" && more.is_empty() {
            break;
        }
        (rest, any) = (more, true);
    }
    any.then_some(rest)
}

/// Where the next part starts, seen from here, and how it goes on from `part`, the one that would end here.
fn joint(s: &str, part: &str) -> Option<(usize, Link)> {
    if s.starts_with([';', '\n']) {
        return Some((1, Link::Next));
    }
    let after = s.strip_prefix(',').unwrap_or(s);
    let comma = after.len() < s.len();
    let gap = after.trim_start();
    let found = |rest: &str, link| Some((s.len() - rest.len(), link));
    if gap.len() < after.len() {
        let and = lead(gap, &["and"]).map(|(_, r)| r);
        let text = writes(part);
        if !text {
            let but = lead(gap, &["but"]).map(|(_, r)| r);
            // Without one of these before it, "Don't save" is the name of a button.
            if comma || and.is_some() || but.is_some() {
                let rest = but.or(and).unwrap_or(gap);
                if let Some(no) = negated(rest) {
                    return found(no, Link::Not);
                }
                if let Some((_, no)) = lead(rest, &["not"]).filter(|(_, r)| !r.is_empty() && and.is_none()) {
                    return found(no, Link::Not);
                }
            }
            if let Some(rest) = but.filter(|r| starts_step(polite(r))) {
                return found(rest, Link::Next);
            }
            if let Some(rest) = change(gap, comma) {
                return found(rest, Link::Instead);
            }
        }
        let next = and.unwrap_or(gap);
        // "Find the folder Claude, and if it is there then tell me what is in it": the next step only happens after the first anyway.
        if let Some((_, rest)) = lead(next, IFS).filter(|_| !text) {
            let rest = rest.trim_start_matches([',', ' ']);
            let rest = lead(rest, &["then"]).map_or(rest, |(_, r)| r).trim_start_matches([',', ' ']);
            if !rest.is_empty() && (starts_step(polite(rest)) || crate::steps::is_question(rest) || crate::know::within(rest)) {
                return found(rest, Link::Next);
            }
        }
        // A question about what was just looked for is a step of its own.
        if let Some(rest) = and.or((comma || lead(gap, &["then"]).is_some()).then_some(gap)).filter(|_| crate::know::finds(part)) {
            let rest = lead(rest, &["then"]).map_or(rest, |(_, r)| r);
            if crate::know::within(rest) {
                return found(rest, Link::Next);
            }
        }
        if let Some((_, rest)) = lead(next, &["after that", "afterwards", "followed by"]) {
            let rest = rest.trim_start_matches([',', ' ']);
            if !rest.is_empty() && (!text || starts_step(rest)) {
                return found(rest, Link::Same);
            }
        }
        // "Now and then" may be the very words to write or to look for.
        if let Some((_, rest)) = lead(next, &["then"]).filter(|(_, r)| !r.is_empty()) {
            if !text && !seeks(part) || starts_step(polite(rest.trim_start_matches([',', ' ']))) || text && lead(rest, &["make it", "make this", "underline it", "save it", "send it", "copy it"]).is_some() {
                return found(rest, Link::Next);
            }
        }
        // Two questions about the computer.
        let fact = |s: &str| crate::steps::parse(s).kind == crate::steps::Kind::Know;
        if let Some(rest) = and.filter(|r| !text && fact(part) && fact(r)) {
            return found(rest, Link::And);
        }
        if let Some(rest) = and.filter(|r| starts_step(r) || !text && !seeks(part) && starts_loose(r)) {
            return found(rest, Link::And);
        }
        // "Search for the club, and can you open its page as well": a second wish, never words to look for.
        if let Some(rest) = and.filter(|_| !text).and_then(|r| lead(r, &["can you", "could you", "would you", "will you", "please", "also"])).map(|(_, r)| polite(r)).map(|r| lead(r, &["also", "please"]).map_or(r, |(_, r)| r)).filter(|r| starts_step(r)) {
            return found(rest, Link::And);
        }
    }
    // "Do not delete it, just save it"
    if let Some((_, rest)) = lead(gap, &["just", "only"]).filter(|(_, r)| comma && !writes(part) && !seeks(part) && (starts_step(r) || starts_loose(r))) {
        return found(rest, Link::Next);
    }
    if comma && (starts_step(gap) || !writes(part) && !seeks(part) && starts_loose(gap)) { found(gap, Link::Next) } else { None }
}

/// Cuts a request where one step ends and the next begins. Text inside quotes is never cut.
fn cut(request: &str) -> Vec<(Link, &str)> {
    let quotes = quoted(request);
    let (mut out, mut start, mut at, mut link) = (Vec::new(), 0, 0, Link::Next);
    while at < request.len() {
        if let Some(q) = quotes.iter().find(|q| q.0 == at) {
            at = q.1;
        } else if let Some((n, next)) = joint(&request[at..], &request[start..at]) {
            out.push((link, &request[start..at]));
            at += n;
            (start, link) = (at, next);
        } else {
            at += request[at..].chars().next().map_or(1, char::len_utf8);
        }
    }
    out.push((link, &request[start..]));
    out.iter().map(|(l, p)| (*l, p.trim_matches(|c: char| c == ',' || c.is_whitespace()))).collect()
}

/// Is this one step, and not two with "and" between them?
pub fn one_part(s: &str) -> bool {
    cut(s).len() == 1
}

/// The words of `before` that say what to do, "turn on" for "turn on Dark theme".
pub fn verb(before: &str) -> Option<&'static str> {
    const VERBS: &[&str] = &[
        "right click", "right-click", "double click", "double-click", "turn on", "turn off", "switch on", "switch off", "switch to", "go to", "click", "press", "tap", "hit", "select", "choose", "open",
        "launch", "start", "check", "uncheck", "tick", "untick", "enable", "disable", "toggle", "expand", "close", "scroll", "minimize", "minimise", "maximize", "maximise", "show",
    ];
    lead(polite(before), VERBS).map(|(v, _)| v)
}

/// "Italic" after "click Bold" is "click Italic", and "up" after "scroll down" is "scroll up".
pub fn go_on(before: Option<&str>, part: &str) -> String {
    let part = part.trim_end_matches(['.', '!', ' ']);
    let part = tail(part, &["instead"]).map_or(part, |(r, _)| r).trim_end_matches([',', ' ']);
    let Some(before) = before.filter(|_| !starts_step(part)) else { return part.into() };
    for (a, b) in [("up", "down"), ("on", "off"), ("left", "right"), ("in", "out")] {
        for (new, old) in [(a, b), (b, a)] {
            if part.eq_ignore_ascii_case(new) && before.split(' ').any(|w| w.eq_ignore_ascii_case(old)) {
                return before.split(' ').map(|w| if w.eq_ignore_ascii_case(old) { new } else { w }).collect::<Vec<_>>().join(" ");
            }
        }
    }
    // "Set the volume to 30, no, 50", "80, actually make that 35".
    let part = lead(part, &["make that", "make it", "to", "change it to", "set it to", "go with"]).filter(|(_, r)| crate::steps::number(r.trim_end_matches('%')).is_some()).map_or(part, |(_, r)| r);
    let end = before.trim_end_matches(['%', ' ']);
    if let (Some((head, last)), Some(_)) = (end.rsplit_once(' '), crate::steps::number(part.trim_end_matches('%'))) {
        if crate::steps::number(last).is_some() && lead(before, &["set", "volume", "turn", "change", "put", "scroll", "wait"]).is_some() {
            return format!("{head} {part}");
        }
    }
    verb(before).map_or(part.into(), |v| format!("{v} {part}"))
}

/// The steps that are left once everything taken back is gone, or why there is nothing to do.
pub fn settle(request: &str) -> Result<Vec<String>, &'static str> {
    const NOT: &str = "Nothing was done, because you said not to.";
    let said = words(request);
    let both = |a: &str, b: &str| said.windows(3).any(|w| w[0] == a && w[2] == b && ["and", "or"].contains(&w[1].as_str()));
    if lead(polite(request), &["turn", "switch"]).is_some() && (both("on", "off") || both("off", "on")) {
        return Err("Nothing was done: that asks for both on and off. Say which one you want.");
    }
    let same = |a: &str, b: &str| {
        let (a, b) = (parse(a), parse(b));
        key(&a.target) == key(&b.target) || !a.other.is_empty() && key(&a.other) == key(&b.target)
    };
    let mut out: Vec<String> = vec![];
    let (mut ruled, mut no) = (false, false);
    for (link, part) in cut(request) {
        let (link, part) = match link {
            Link::Next | Link::And | Link::Same if negated(part).is_some() => (Link::Not, negated(part).unwrap_or("")),
            // "Don't open Paint and click Bold" rules out both.
            Link::And if no => (Link::Not, part),
            other => (other, part),
        };
        no = link == Link::Not;
        ruled |= no;
        let before = out.last().cloned();
        match link {
            Link::Not if part.is_empty() => out.clear(),
            Link::Not => {
                let part = go_on(before.as_deref(), part);
                out.retain(|o| !same(o, &part));
            }
            Link::Instead => match negated(part) {
                Some(rest) if !rest.is_empty() => {
                    ruled = true;
                    out.retain(|o| !same(o, rest));
                }
                _ => {
                    out.pop();
                    if part.is_empty() || negated(part).is_some() || stops(part).is_some() || ["thanks", "thank you"].contains(&key(part).as_str()) {
                        ruled = true;
                    } else {
                        out.push(go_on(before.as_deref(), part));
                    }
                }
            },
            Link::Same => out.push(go_on(before.as_deref(), part)),
            _ if part.is_empty() => {}
            _ => out.push(part.into()),
        }
    }
    if out.is_empty() && ruled { Err(NOT) } else { Ok(out) }
}

/// The person changed their mind in this sentence, and what is left of it is not clear: "volume to 60, wait, 40 is better".
pub fn unsure(request: &str, known: &dyn Fn(&str) -> bool) -> bool {
    const SURE: &[&str] = &["no wait", "wait no", "i mean", "i meant", "correction", "no make that", "scratch that", "on second thought", "on second thoughts"];
    const MAYBE: &[&str] = &[", no", ", wait", ", actually", ", sorry", ", er", ", hmm", ". actually", ". no"];
    if request.contains(['"', '\u{201C}']) {
        return false;
    }
    let left = |s: &str| {
        let (k, low) = (format!(" {} ", key(s)), s.to_lowercase());
        let mark = MAYBE.iter().any(|m| low.find(m).is_some_and(|i| !low[i + m.len()..].starts_with(|c: char| c.is_alphanumeric())));
        SURE.iter().any(|m| k.contains(&format!(" {m} "))) || !writes(s) && mark
    };
    let sure = |s: &String| !left(s) && (starts_step(polite(s)) || parse(s).kind != crate::steps::Kind::Press || known(s));
    left(request) && settle(request).is_ok_and(|all| !all.iter().all(sure))
}

/// "Clicking Bold" to "click Bold".
pub fn from_ing(s: &str) -> Option<String> {
    let (first, rest) = s.split_once(' ').unwrap_or((s, ""));
    let base = first.to_lowercase().strip_suffix("ing")?.to_string();
    let short = base.get(..base.len().saturating_sub(1)).unwrap_or("").to_string();
    [base.clone(), format!("{base}e"), short].into_iter().map(|b| format!("{b} {rest}")).find(|b| starts_step(b))
}

/// The request without what is only politeness: "hey, would you mind opening Paint for me?" is "open Paint".
pub fn tidy(raw: &str) -> String {
    let (mut s, mut asked) = (raw.trim(), false);
    // What people say to another assistant.
    if let Some((_, rest)) = lead(s, &["okay google", "ok google", "hey google", "hey siri", "alexa", "hey cortana"]) {
        let rest = rest.trim_start_matches([',', ' ']);
        s = if starts_step(polite(rest)) || crate::steps::is_question(rest) { rest } else { s };
    }
    loop {
        if let Some(plain) = lead(s, MIND).and_then(|(_, r)| from_ing(r)) {
            return tidy(plain.trim_end_matches(['?', ' ']));
        }
        let Some((word, rest)) = lead(s, FILLERS) else { break };
        let more = rest.trim_start_matches([',', '.', '!', ' ']);
        let clear = more.len() < rest.len() || starts_step(more) || crate::steps::is_question(more) || lead(more, FILLERS).is_some() || lead(more, MIND).is_some() || negated(more).is_some();
        if more.is_empty() || !clear {
            break;
        }
        asked |= word.ends_with("you");
        s = more;
    }
    // "Can you open Paint?" is no question.
    if asked && starts_step(s) {
        s = s.trim_end_matches(['?', ' ']);
    }
    while let Some((rest, said)) = tail(s.trim_end_matches(['.', '!', '?', ' ']), TAILS) {
        let comma = rest.ends_with(',');
        let rest = rest.trim_end_matches([',', ' ']);
        let last = cut(rest).last().map_or("", |p| p.1);
        // What is to be written keeps every word, and so does what is to be looked for.
        // "Google red shoes please" and "search for shoes on Google for me" end politely all the same; "dance for me" is a song.
        let sure = comma || said == "please" || asked && said == "for me" || crate::web::names_place(last);
        if words(last).len() < 2 || writes(last) || seeks(last) && !sure || !starts_step(polite(last)) {
            break;
        }
        s = rest;
    }
    s.into()
}

/// Any plain way of saying stop.
pub fn stops(text: &str) -> Option<Stop> {
    const BEFORE: &[&str] = &["hold on", "wait", "no", "oh", "hey", "please", "ok", "okay", "um", "uh", "actually", "just"];
    const AFTER: &[&str] = &["right now", "now", "please", "it", "that", "this", "everything", "all of it", "doing that", "there", "deepdive", "deep dive"];
    let said = key(text);
    let (mut s, mut held) = (said.as_str(), false);
    while let Some((word, rest)) = lead(s, BEFORE) {
        held |= word == "hold on";
        s = rest;
    }
    while let Some((rest, _)) = tail(s, AFTER).filter(|(r, _)| !r.is_empty()) {
        s = rest;
    }
    match s {
        "stop" | "stop stop" | "cancel" | "abort" | "halt" | "never mind" | "nevermind" | "forget" if s != "forget" || said.ends_with("forget it") => Some(Stop::All),
        _ if words(s).iter().all(|w| w == "stop") && !s.is_empty() => Some(Stop::All),
        "leave it as it is" | "leave it as is" | "leave it alone" | "do nothing" | "i didn t ask for" | "i did not ask for" | "i didnt ask for" | "don t" | "dont" | "do not" | "don t do" | "dont do" | "do not do" => Some(Stop::This),
        "leave" if said.contains("leave it") => Some(Stop::This),
        "" if held => Some(Stop::This),
        _ => None,
    }
}

/// What to say to words that ask for nothing.
pub fn small_talk(text: &str) -> Option<&'static str> {
    let said = key(text);
    Some(match said.as_str() {
        "hello" | "hi" | "hey" | "hi there" | "hello there" | "hey there" | "good morning" | "good afternoon" | "good evening" => "Hello. Tell me what to do, for example: open Notepad and type hello.",
        "thanks" | "thank you" | "thanks a lot" | "thank you so much" | "great thanks" | "ok thanks" | "ok thank you" => "You're welcome.",
        _ if stops(text).is_some() => "Nothing is running right now.",
        _ if crate::hub::Shared::plain_answer(text) => "I have not asked anything just now. Tell me what to do.",
        _ => return None,
    })
}

/// Said while something runs, this takes its place: "actually click Italic instead".
pub fn replaces(text: &str) -> bool {
    let s = text.trim();
    let instead = tail(s.trim_end_matches(['.', '!']), &["instead"]).is_some() && !writes(s);
    change(s, true).map_or(instead && starts_step(polite(s)), starts_step)
}

/// Does this only point at something, without naming it: "it", "here"?
pub fn points(target: &str) -> bool {
    ["it", "that", "this", "here", "there"].contains(&key(target).as_str())
}

/// "Press tab 3 times": the step, and how often. Typed text is left alone.
pub fn repeated(raw: &str) -> Option<(&str, u32)> {
    let s = polite(raw);
    let (rest, n) = match tail(s, &["twice", "thrice", "times"])? {
        (r, "twice") => (r, 2),
        (r, "thrice") => (r, 3),
        (r, _) => r.rsplit_once(' ').and_then(|(r, n)| Some((r, crate::steps::number(n)?)))?,
    };
    let step = parse(rest);
    (matches!(step.kind, Kind::Keys | Kind::Press) && step.plain && (2..=20).contains(&n) && words(rest).len() > 1).then_some((rest, n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn politeness_is_no_part_of_it() {
        for (said, want) in [
            ("can you click Bold for me", "click Bold"), ("click Bold, thanks", "click Bold"), ("go ahead and click Bold", "click Bold"), ("hey, click Bold", "click Bold"), ("Um, click Bold", "click Bold"),
            ("would you mind clicking Bold", "click Bold"), ("would you mind opening Paint?", "open Paint"), ("could you please type hello in Name", "type hello in Name"), ("click Bold please.", "click Bold"),
            ("don't forget to click Save", "click Save"), ("do you mind closing this window", "close this window"),
            // Every word here is meant.
            ("type thanks", "type thanks"), ("type hello, thanks", "type hello, thanks"), ("search for how to say thank you", "search for how to say thank you"), ("click Buy now", "click Buy now"),
            ("click Thanks", "click Thanks"), ("right click Bold", "right click Bold"), ("ok", "ok"), ("Hello", "Hello"), ("so far so good", "so far so good"), ("what is the time?", "what is the time?"),
        ] {
            assert_eq!(tidy(said), want, "{said}");
        }
    }

    #[test]
    fn minds_are_changed() {
        for (said, want) in [
            ("click Bold, no, click Italic", vec!["click Italic"]), ("open Paint, actually open Notepad", vec!["open Notepad"]), ("scroll down, I mean up", vec!["scroll up"]), ("click Bold, no wait, Italic", vec!["click Italic"]),
            ("click Bold but don't click Italic", vec!["click Bold"]), ("click Bold, not Italic", vec!["click Bold"]), ("don't click Bold, click Italic", vec!["click Italic"]),
            ("click Bold, after that click Italic", vec!["click Bold", "click Italic"]), ("click Bold followed by Italic", vec!["click Bold", "click Italic"]),
            ("open Paint, no, Notepad instead", vec!["open Notepad"]), ("click Bold, wait 3 seconds", vec!["click Bold", "wait 3 seconds"]),
            // Names and typed words that only look like it.
            ("click Don't save", vec!["click Don't save"]), ("click Not now", vec!["click Not now"]), ("type no, I mean it in Name", vec!["type no, I mean it in Name"]), ("type now and then in Name", vec!["type now and then in Name"]),
            ("type See you then in Name", vec!["type See you then in Name"]), ("type hello then press enter", vec!["type hello", "press enter"]), ("type 'don't stop' in Name", vec!["type 'don't stop' in Name"]),
        ] {
            assert_eq!(settle(said), Ok(want.into_iter().map(String::from).collect()), "{said}");
        }
        for said in ["don't click Send", "do not open Paint", "click Send, actually no don't", "open Paint but don't open Paint", "turn on and off Dark theme", "don't open Paint and click Bold", "click Send, no"] {
            assert!(settle(said).is_err(), "{said}: {:?}", settle(said));
        }
    }

    #[test]
    fn stop_in_other_words() {
        for said in ["stop", "Stop.", "wait, stop", "no, stop that", "please stop now", "cancel that", "never mind", "stop everything", "forget it"] {
            assert_eq!(stops(said), Some(Stop::All), "{said}");
        }
        for said in ["don't", "don't do that", "no, don't", "hold on"] {
            assert_eq!(stops(said), Some(Stop::This), "{said}");
        }
        for said in ["no", "wait", "stop the music", "forget that", "wait 3 seconds", "cancel my order", "don't click Bold", "click Stop"] {
            assert_eq!(stops(said), None, "{said}");
        }
        assert!(replaces("actually click Italic instead") && replaces("no, open Paint") && replaces("click Italic instead"));
        assert!(!replaces("click Italic") && !replaces("wait 3 seconds") && !replaces("type use this instead"));
    }

    #[test]
    fn again_and_again() {
        assert_eq!(repeated("press tab 3 times"), Some(("press tab", 3)));
        assert_eq!(repeated("click Next twice"), Some(("click Next", 2)));
        for said in ["type hello 3 times", "click 7 times", "press tab", "scroll down five times", "click Times"] {
            assert_eq!(repeated(said), None, "{said}");
        }
    }
}
