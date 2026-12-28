//! Small text helpers. No regular expressions: they would cost more memory than the whole of this crate.

/// Undoes lookalike tricks: fullwidth and "mathematical" letters, invisible characters, ids_with_underscores, camelCase.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut last = ' ';
    for c in text.chars() {
        let c = match c as u32 {
            0xFF01..=0xFF5E => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            0x3000 | 0xA0 | 0x2000..=0x200A | 0x202F | 0x205F => ' ',
            n @ 0x1D400..=0x1D6A3 => {
                let k = ((n - 0x1D400) % 52) as u8;
                (if k < 26 { b'A' + k } else { b'a' + k - 26 }) as char
            }
            _ if invisible(c) => continue,
            _ => c,
        };
        let c = if c == '_' || c == '-' || c.is_control() { ' ' } else { c };
        if last.is_lowercase() && c.is_uppercase() || c == ' ' && last != ' ' {
            out.push(' ');
        }
        if c != ' ' {
            out.push(c);
        }
        last = c;
    }
    out.truncate(out.trim_end().len());
    out
}

fn invisible(c: char) -> bool {
    matches!(c as u32,
        0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F
        | 0xFE00..=0xFE0F | 0xFEFF | 0xFFF9..=0xFFFB | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

/// A letter that is not plain English, or an accent that can be stacked on one.
pub fn foreign(s: &str) -> bool {
    s.chars().any(|c| !c.is_ascii() && (c.is_alphanumeric() || matches!(c as u32, 0x300..=0x36F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)))
}

/// Lower-case words, for comparing what was said with what is on screen.
pub fn words(s: &str) -> Vec<String> {
    clean(s).to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(Into::into).collect()
}

/// The key under which something said is remembered.
pub fn key(s: &str) -> String {
    words(s).join(" ")
}

/// Does `inside` appear in `all`, whole words in order?
pub fn has_run(all: &[String], inside: &[String]) -> bool {
    !inside.is_empty() && all.windows(inside.len()).any(|w| w == inside)
}

pub fn shorten(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some(_) => s.chars().take(max.saturating_sub(1)).chain(['\u{2026}']).collect(),
        None => s.to_string(),
    }
}

/// Screen text made safe to put inside quotation marks in a prompt or a question.
pub fn tame(s: &str, max: usize) -> String {
    let flat: String = s
        .chars()
        .filter(|c| !invisible(*c))
        .map(|c| match c {
            '"' | '\u{201C}' | '\u{201D}' => '\'',
            c if c.is_control() || c.is_whitespace() => ' ',
            c => c,
        })
        .collect();
    shorten(&flat.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "), max)
}

/// How alike two words are, from 0 to 1: the same measure as Python's `difflib`, which the shortlist was tuned with.
pub fn ratio(a: &str, b: &str) -> f32 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    2.0 * matched(&a, &b) as f32 / (a.len() + b.len()) as f32
}

fn matched(a: &[char], b: &[char]) -> usize {
    let (mut at_a, mut at_b, mut best) = (0, 0, 0);
    let mut row = vec![0usize; b.len() + 1];
    for (i, c) in a.iter().enumerate() {
        for j in (0..b.len()).rev() {
            row[j + 1] = if *c == b[j] { row[j] + 1 } else { 0 };
        }
        for j in 0..b.len() {
            if row[j + 1] > best {
                best = row[j + 1];
                (at_a, at_b) = (i + 1 - best, j + 1 - best);
            }
        }
    }
    if best == 0 {
        return 0;
    }
    best + matched(&a[..at_a], &b[..at_b]) + matched(&a[at_a + best..], &b[at_b + best..])
}

/// If `s` starts with one of `options` as whole words, the option and what follows it.
pub fn lead<'a>(s: &'a str, options: &[&'static str]) -> Option<(&'static str, &'a str)> {
    options.iter().find_map(|o| {
        let head = s.get(..o.len())?;
        let rest = &s[o.len()..];
        let whole = rest.chars().next().is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        (head.eq_ignore_ascii_case(o) && whole).then(|| (*o, rest.trim_start()))
    })
}

/// The same from the other end.
pub fn tail<'a>(s: &'a str, options: &[&'static str]) -> Option<(&'a str, &'static str)> {
    options.iter().find_map(|o| {
        let at = s.len().checked_sub(o.len())?;
        let end = s.get(at..)?;
        let rest = &s[..at];
        let whole = rest.chars().next_back().is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        (end.eq_ignore_ascii_case(o) && whole).then(|| (rest.trim_end(), *o))
    })
}

pub fn without_article(s: &str) -> &str {
    lead(s, &["the", "a", "an", "my"]).filter(|(_, r)| !r.is_empty()).map_or(s, |(_, r)| r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookalikes() {
        assert_eq!(clean("\u{FF33}\u{FF45}\u{FF4E}\u{FF44}"), "Send");
        assert_eq!(clean("Se\u{200b}nd"), "Send");
        assert_eq!(clean("btnDeleteAll"), "btn Delete All");
        assert_eq!(clean("send_button"), "send button");
        assert_eq!(clean("\u{1D412}\u{1D41E}\u{1D427}\u{1D41D}"), "Send");
        assert!(foreign("Se\u{301}nd") && foreign("\u{24C8}end") && !foreign("Save \u{2026}"));
        assert_eq!(tame("a\n\"b\"\u{202E}  c", 60), "a 'b' c");
        assert_eq!(tame("abcdef", 4), "abc\u{2026}");
    }

    #[test]
    fn same_as_difflib() {
        // Values printed by Python's SequenceMatcher(None, a, b).ratio().
        for (a, b, want) in [("export", "exported", 0.857_142_9), ("abcd", "bcde", 0.75), ("qabxcd", "abycdf", 0.666_666_7), ("pdf", "row", 0.0), ("notpad", "notepad", 0.923_076_9)] {
            assert!((ratio(a, b) - want).abs() < 1e-5, "{a} {b} {}", ratio(a, b));
        }
    }

    #[test]
    fn whole_words_only() {
        assert_eq!(lead("Opening it", &["open"]), None);
        assert_eq!(lead("Open  it", &["open"]), Some(("open", "it")));
        assert_eq!(tail("the calculator app", &["app"]), Some(("the calculator", "app")));
        assert_eq!(tail("snapp", &["app"]), None);
        assert_eq!(lead("é", &["open"]), None);
    }
}
