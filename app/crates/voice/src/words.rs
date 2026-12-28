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
}
