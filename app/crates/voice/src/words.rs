//! Turning names into something sayable, and text into sentences.

/// Names a person could read out. Symbols, control characters and invisible marks become spaces,
/// because names come from whatever is on screen and the recogniser cannot use them anyway.
pub fn sayable(names: &[String]) -> Vec<String> {
    const MOST: usize = 150;
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut add = |name: &str| {
        let plain: String = name.chars().map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' }).collect();
        let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
        if plain.chars().any(char::is_alphanumeric) && plain.chars().count() <= 40 && seen.insert(plain.to_lowercase()) {
            out.push(plain);
        }
    };
    for name in names {
        add(name);
        if name.contains(" & ") {
            add(&name.replace(" & ", " and "));
        }
    }
    out.truncate(MOST);
    out
}

/// "press control s" becomes "press ctrl+s", which is how shortcuts are written everywhere else.
pub fn tidy(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    match words.as_slice() {
        [first @ .., control, key] if control.eq_ignore_ascii_case("control") && key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic() => {
            let mut out = first.join(" ");
            if !out.is_empty() {
                out.push(' ');
            }
            out + "ctrl+" + key
        }
        words => words.join(" "),
    }
}

/// What Whisper wrote as a request: without the full stop it puts after everything, with shortcuts as they are written
/// everywhere else, and with the names on screen spelled as they are there.
pub fn written(text: &str, names: &crate::ear::Names) -> String {
    let text = text.trim().trim_end_matches(['.', '!', ',', ' ']).trim_start_matches(['.', ',', '-', ' ']);
    let words: Vec<&str> = text.split_whitespace().collect();
    let known: Vec<(String, &String)> = names.apps.iter().chain(&names.names).map(|n| (joined(n), n)).filter(|n| n.0.len() >= 4).collect();
    let (mut out, mut at) = (Vec::new(), 0);
    while at < words.len() {
        // A step begins at the start, after a comma, and after "and", "then" or "please".
        let fresh = words[..at].last().is_none_or(|w| w.ends_with([',', ';']) || at < 4 && words[..at].iter().all(|w| LEADS.contains(&letters(w).as_str())) || ["and", "then", "please"].contains(&letters(w).as_str()));
        if fresh && at + 1 < words.len() && ["type", "write", "search", "say", "find"].contains(&letters(words[at]).as_str()) {
            out.extend(words[at..].iter().map(|w| w.to_string())); // the person's own words, not a name
            break;
        }
        if fresh || ["press", "hit", "hold"].contains(&letters(words[at - 1]).as_str()) {
            if let Some((n, keys)) = shortcut(&words[at..]) {
                out.push(keys);
                at += n;
                continue;
            }
        }
        let found = (1..=4.min(words.len() - at)).rev().find_map(|n| {
            let ends = [words[at], words[at + n - 1]];
            if ends.iter().any(|w| w.eq_ignore_ascii_case("and")) {
                return None;
            }
            let here = joined(&words[at..at + n].join(" "));
            known.iter().find(|k| k.0 == here).map(|k| (n, k.1))
        });
        match found {
            // Only the letters may differ in size and spacing; nothing is ever turned into another word.
            Some((n, name)) => {
                let end: String = words[at + n - 1].chars().rev().take_while(|c| matches!(c, ',' | '?' | ';')).collect();
                out.push(format!("{name}{end}"));
                at += n;
            }
            None => {
                out.push(words[at].to_string());
                at += 1;
            }
        }
    }
    out.join(" ")
}

/// Said before a request without being part of it.
const LEADS: &[&str] = &["please", "can", "could", "would", "will", "you", "now", "um", "uh", "ok", "okay", "hey", "so", "just"];

/// "Ctrl S", "control-shift-T", "control plus": how many words it takes, and how it is written everywhere else.
fn shortcut(words: &[&str]) -> Option<(usize, String)> {
    const KEYS: &[&str] = &["tab", "enter", "escape", "esc", "space", "delete", "backspace", "home", "end", "up", "down", "left", "right", "plus", "minus"];
    let mut held: Vec<&str> = vec![];
    for (n, word) in words.iter().enumerate().take(6) {
        let end = word.trim_end_matches([',', ';', '?']);
        let parts: Vec<String> = end.split(['-', '+']).filter(|p| !p.is_empty()).map(str::to_lowercase).collect();
        for (i, part) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            match part.as_str() {
                "control" | "ctrl" => held.push("ctrl"),
                "shift" => held.push("shift"),
                "alt" | "alts" => held.push("alt"),
                "windows" | "win" => held.push("win"),
                // It joins two keys, unless it is the last thing said.
                "plus" if !last || end.len() == word.len() && words.get(n + 1).is_some_and(|w| letters(w).len() == 1) => {}
                key if last && !held.is_empty() && (key.chars().count() == 1 || KEYS.contains(&key) || key.strip_prefix('f').is_some_and(|n| n.parse::<u8>().is_ok())) => {
                    return Some((n + 1, format!("{}+{key}{}", held.join("+"), &word[end.len()..])));
                }
                _ => return None,
            }
        }
    }
    None
}

/// The letters of a name, whether its "and" is said, written as "&" or left out.
fn joined(s: &str) -> String {
    s.split_whitespace().filter(|w| !w.eq_ignore_ascii_case("and")).map(letters).collect()
}

fn letters(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// How many letters have to be changed, added or left out.
fn apart(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut last = std::mem::replace(&mut row[0], i + 1);
        for j in 0..b.len() {
            let here = (last + (b[j] != x) as usize).min(row[j] + 1).min(row[j + 1] + 1);
            last = std::mem::replace(&mut row[j + 1], here);
        }
    }
    row[b.len()]
}

/// If the words begin with this name, perhaps after a greeting, what comes after it.
pub fn after_name<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let name = letters(name);
    let slips = match name.chars().count() {
        0 => return None,
        1..=5 => 0,
        6..=9 => 1,
        _ => 2,
    };
    let ends: Vec<usize> = text.char_indices().filter(|(i, c)| !c.is_whitespace() && text[i + c.len_utf8()..].chars().next().is_none_or(char::is_whitespace)).map(|(i, c)| i + c.len_utf8()).collect();
    for skip in 0..=2.min(ends.len()) {
        let from = if skip == 0 { 0 } else { ends[skip - 1] };
        if !text[..from].split_whitespace().all(|w| ["hey", "hi", "hello", "ok", "okay", "yo", "so", "um", "uh", "there", "good", "morning", "afternoon", "evening"].contains(&letters(w).as_str())) {
            break;
        }
        let best = ends[skip..].iter().take(6).map(|&e| (apart(&letters(&text[from..e]), &name), e)).min_by_key(|b| b.0);
        if let Some((_, end)) = best.filter(|b| b.0 <= slips) {
            return Some(text[end..].trim_start_matches([',', '.', '!', '?', ' ']));
        }
    }
    None
}

/// The same for a name and the other ways it was heard when the person tried it.
pub fn after_any<'a>(text: &'a str, name: &str, sounds: &[String]) -> Option<&'a str> {
    after_name(text, name).or_else(|| sounds.iter().find_map(|s| after_name(text, s)))
}

/// What is wrong with a name to wake at.
pub fn advice(name: &str) -> Option<&'static str> {
    let l = letters(name);
    let vowel = |c: char| "aeiouy".contains(c);
    let parts = l.chars().zip(std::iter::once(' ').chain(l.chars())).filter(|(c, before)| vowel(*c) && !vowel(*before)).count();
    let spoken = l.strip_suffix('e').map_or(parts, |s| parts - (parts > 1 && !s.ends_with(vowel)) as usize);
    if l.is_empty() {
        None
    } else if !name.is_ascii() {
        Some("Only names in English letters are heard for now")
    } else if ["computer", "hello", "okay", "google", "alexa", "siri", "cortana", "windows", "music", "open", "please", "sorry", "really", "maybe"].contains(&l.as_str()) {
        Some("This is said often, so it would wake up by mistake. A rarer name works better")
    } else if l.len() < 5 || spoken < 2 {
        Some("Short names are often misheard. Two or three syllables work best")
    } else if l.len() > 24 {
        Some("Long names are easily broken by a pause. Two or three syllables work best")
    } else {
        None
    }
}

/// Text fit to be spoken: no control characters, no invisible marks that reorder or hide text,
/// and none of the marks models put round words, which would be read out as "asterisk".
pub fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '*' | '`' | '#' | '_' | '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'))
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .collect()
}

/// Collects an answer that arrives in pieces and hands back each sentence as soon as it is complete.
#[derive(Default)]
pub struct Sentences {
    held: String,
}

impl Sentences {
    /// A sentence longer than this is cut at a comma or a space, so talking starts and stops promptly.
    const LONG: usize = 240;

    pub fn push(&mut self, piece: &str) -> Vec<String> {
        self.held.push_str(piece);
        let mut out = Vec::new();
        while let Some(end) = self.end() {
            let rest = self.held.split_off(end);
            let done = std::mem::replace(&mut self.held, rest);
            Self::keep(&mut out, &done);
        }
        out
    }

    /// Whatever is left once the answer is over.
    pub fn finish(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        Self::keep(&mut out, &std::mem::take(&mut self.held));
        out
    }

    fn keep(out: &mut Vec<String>, text: &str) {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.chars().any(char::is_alphanumeric) {
            out.push(text);
        }
    }

    fn end(&self) -> Option<usize> {
        let (mut comma, mut space, mut last) = (None, None, ' ');
        for (count, (at, c)) in self.held.char_indices().enumerate() {
            if c == '\n' || matches!(c, '。' | '！' | '？') || (c.is_whitespace() && matches!(last, '.' | '!' | '?')) {
                return Some(at + c.len_utf8());
            }
            if c.is_whitespace() {
                if matches!(last, ',' | ';' | ':') {
                    comma = Some(at);
                }
                space = Some(at);
            }
            if count >= Self::LONG {
                return Some(comma.or(space).filter(|&at| at > 0).unwrap_or(at));
            }
            last = c;
        }
        None
    }
}

pub fn sentences(text: &str) -> Vec<String> {
    let mut s = Sentences::default();
    let mut out = s.push(text);
    out.extend(s.finish());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        sayable(&list.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn names_a_person_can_say() {
        assert_eq!(names(&["Bold \u{2605}", "", "\u{2605}", "Bold", "bold", "'", &"x".repeat(50)]), ["Bold"]);
        assert_eq!(names(&["Network & internet"]), ["Network internet", "Network and internet"]);
        assert_eq!(names(&["Einf\u{fc}gen", "Don't save"]), ["Einf\u{fc}gen", "Don't save"]);
        assert_eq!(names(&["Save\0\u{1b}[31m\r\nas\u{202e}x\u{200b}"]), ["Save 31m as x"]);
        let many: Vec<String> = (0..400).map(|i| format!("Item {i}")).collect();
        assert_eq!(sayable(&many).len(), 150);
    }

    #[test]
    fn shortcuts() {
        assert_eq!(tidy("press control s"), "press ctrl+s");
        assert_eq!(tidy(" Control A "), "ctrl+A");
        assert_eq!(tidy("open control panel"), "open control panel");
        assert_eq!(tidy("remote control"), "remote control");
        assert_eq!(tidy(""), "");
    }

    #[test]
    fn sentences_as_they_arrive() {
        let mut s = Sentences::default();
        assert!(s.push("It costs 3.50 in to").is_empty());
        assert_eq!(s.push("tal. Shall I"), ["It costs 3.50 in total."]);
        assert_eq!(s.push(" go on?\nYes"), ["Shall I go on?"]);
        assert_eq!(s.finish(), ["Yes"]);
        assert!(s.finish().is_empty());
        assert!(sentences(" ... \n - \n").is_empty());
    }

    #[test]
    fn long_text_is_cut_and_nothing_is_lost() {
        let long = "one two, three ".repeat(60);
        let parts = sentences(&long);
        assert!(parts.len() > 2 && parts.iter().all(|p| p.chars().count() <= 241), "{parts:?}");
        assert_eq!(parts.join(" "), long.trim());
        let solid = "\u{e9}".repeat(700);
        assert_eq!(sentences(&solid).concat(), solid);
    }

    #[test]
    fn marks_are_not_read_out() {
        assert_eq!(plain("**Bold** `x`\n# Title\t1\u{7}\u{202e}\u{200b}"), "Bold x\n Title 1 ");
    }

    #[test]
    fn what_was_written_becomes_a_request() {
        let list = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let n = crate::ear::Names { names: list(&["Dark theme", "Save draft", "File", "Network internet"]), apps: list(&["Notepad", "Visual Studio Code"]) };
        for (said, want) in [
            ("Open note pad.", "Open Notepad"),
            ("open visual studio code, then click dark theme.", "open Visual Studio Code, then click Dark theme"),
            ("Press Ctrl S.", "Press ctrl+s"),
            ("Press Control-Shift-T", "Press ctrl+shift+t"),
            ("press enter", "press enter"),
            ("Click network and internet.", "Click Network internet"),
            ("click file and save draft", "click File and Save draft"),
            ("Type save draft.", "Type save draft"),
            ("So let's save drafts.", "So let's save drafts"),
            ("How much space is left?", "How much space is left?"),
            ("Set the volume to 30%.", "Set the volume to 30%"),
            ("...", ""),
        ] {
            assert_eq!(written(said, &n), want);
        }
    }

    /// The lines written for this, one a line; see app/TESTPLAN.md.
    #[test]
    fn every_line_is_written_as_expected() {
        let mut wrong = vec![];
        for line in include_str!("../tests/said.jsonl").lines().filter(|l| !l.trim().is_empty()) {
            let v: serde_json::Value = serde_json::from_str(line).expect("one JSON object a line");
            let list = |k: &str| v[k].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect::<Vec<_>>();
            let heard = v["heard"].as_str().expect("what was heard");
            let got = if v["kind"] == "written" { Some(written(heard, &crate::ear::Names { names: list("names"), apps: list("apps") })) } else { after_name(heard, v["name"].as_str().expect("a name")).map(String::from) };
            let good = if v["expect"].is_array() { got.as_ref().is_some_and(|g| list("expect").contains(g)) } else { got.as_deref() == v["expect"].as_str() };
            if !good {
                wrong.push(format!("{} {heard:?} became {got:?}, should be {}", v["id"], v["expect"]));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn it_answers_to_its_name_only() {
        for (text, name, rest) in [
            ("Deep Dive.", "Deep Dive", ""),
            ("Hey, deep dive, open Notepad.", "Deep Dive", "open Notepad."),
            ("DeepDive! What's the time?", "Deep Dive", "What's the time?"),
            ("Hey Jarvis.", "jarvis", ""),
            ("Jarvis's open it", "Jarvis", "open it"),
        ] {
            assert_eq!(after_name(text, name), Some(rest), "{text}");
        }
        for (text, name) in [("I like to deep dive", "Deep Dive"), ("Deep", "Deep Dive"), ("Keep driving", "Deep Dive"), ("Travis", "Jarvis"), ("Hey", "Jarvis"), ("", "Jarvis"), ("Anna", "Hanna"), ("x", "")] {
            assert_eq!(after_name(text, name), None, "{text}");
        }
    }

    #[test]
    fn other_ways_the_name_was_heard_count() {
        let sounds = ["Quinn".to_string(), "Hey Gwen.".into(), " ".into()];
        for (text, rest) in [("Qwen, open Notepad.", Some("open Notepad.")), ("Hey, Quinn! What's up?", Some("What's up?")), ("Hey Gwen", Some("")), ("Quint open it", None), ("Gwen, open it", None), ("Queen", None)] {
            assert_eq!(after_any(text, "qwen", &sounds), rest, "{text}");
        }
        assert_eq!(after_any("Quinn", "qwen", &[]), None);
    }

    #[test]
    fn names_that_do_not_work_well_are_told() {
        assert!(advice("Al").is_some() && advice("Blake").is_some() && advice("Computer").is_some() && advice("ज़ारा").is_some());
        for good in ["Deep Dive", "Jarvis", "Friday", "Matilda", ""] {
            assert_eq!(advice(good), None, "{good}");
        }
    }
}
