//! English text to the sounds the KittenTTS voices were trained on.
//!
//! The word list, the rules for endings (-s, -ed, -ing), stress and little words follow misaki 0.9.4 (hexgrad, Apache-2.0),
//! which the voices were trained with, rewritten for Rust and cut to one list and one way of speaking. Misaki asks a
//! language library what kind of word each one is; here the word before it decides.

use crate::guess::Guess;
use std::{cell::OnceCell, path::{Path, PathBuf}};

const VOWELS: &str = "AIOQWYaiuæɑɒɔəɛɜɪʊʌᵻ";
const CONSONANTS: &str = "bdfhjklmnpstvwzðŋɡɹɾʃʒʤʧθ";
const TAUS: &str = "AIOWYiuæɑəɛɪɹʊʌ";
const PAUSES: &str = ";:,.!?—…";
/// Longest piece the voices take well.
const LONG: usize = 350;

/// Written one way, said another.
const SHORT: &[(&str, &str)] = &[
    ("ctrl", "control"), ("esc", "escape"), ("del", "delete"), ("exe", "E X E"), ("kb", "kilobytes"), ("mb", "megabytes"), ("gb", "gigabytes"),
    ("ms", "milliseconds"), ("vs", "versus"), ("etc", "et cetera"), ("eg", "for example"), ("ie", "that is"), ("mr", "mister"), ("mrs", "missus"), ("dr", "doctor"),
];

pub struct Sayer {
    words: String,
    folder: PathBuf,
    guess: OnceCell<Option<Guess>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Word,
    /// Part of a number: never a noun or a verb.
    Number,
    Mark,
}

struct Bit {
    text: String,
    kind: Kind,
    space: bool,
}

impl Sayer {
    pub fn open(folder: &Path) -> Option<Self> {
        let words = std::fs::read_to_string(folder.join("words.txt")).ok()?;
        Some(Self { words, folder: folder.join("g2p\\g2p_bart_en_us"), guess: OnceCell::new() })
    }

    /// The sounds of a sentence, in pieces short enough to speak; nothing if it is not written in Latin letters.
    pub fn sounds(&self, text: &str) -> Vec<String> {
        let latin = |c: char| c.is_ascii_alphabetic() || ('\u{c0}'..'\u{250}').contains(&c);
        let (all, ours) = (text.chars().filter(|c| c.is_alphabetic()).count(), text.chars().filter(|&c| latin(c)).count());
        if (all - ours) * 3 > all {
            return Vec::new();
        }
        let bits = split(text);
        let mut out: Vec<String> = Vec::new();
        // From the end, because "the", "to" and a few others depend on the sound that follows.
        let (mut vowel, mut next) = (None, "");
        for (i, b) in bits.iter().enumerate().rev() {
            let s = if b.kind == Kind::Mark { b.text.clone() } else { self.word(b, i.checked_sub(1).map(|p| &bits[p]), vowel, next) };
            if let Some(c) = s.chars().find(|&c| VOWELS.contains(c) || CONSONANTS.contains(c) || PAUSES.contains(c)) {
                vowel = (!PAUSES.contains(c)).then(|| VOWELS.contains(c));
            }
            next = &b.text;
            out.push(if b.space && i > 0 { format!(" {s}") } else { s });
        }
        out.reverse();
        let all = out.concat().replace('ɾ', "T").replace('ʔ', "t");
        let mut parts = vec![String::new()];
        for word in all.split_whitespace() {
            let last = parts.last_mut().unwrap();
            if last.chars().count() + word.chars().count() > LONG {
                parts.push(word.into());
            } else {
                last.push_str(if last.is_empty() { "" } else { " " });
                last.push_str(word);
            }
        }
        parts.retain(|p| p.chars().any(|c| VOWELS.contains(c) || CONSONANTS.contains(c)));
        parts
    }

    fn word(&self, b: &Bit, before: Option<&Bit>, vowel: Option<bool>, next: &str) -> String {
        let w = b.text.as_str();
        let low = w.to_lowercase();
        let before = before.filter(|p| p.kind != Kind::Mark).map(|p| p.text.to_lowercase()).unwrap_or_default();
        let names_next = matches!(before.as_str(), "the" | "a" | "an" | "this" | "that" | "my" | "your" | "its" | "their" | "no" | "each" | "every" | "of");
        match low.as_str() {
            "a" if vowel.is_some() && !names_next => return "ɐ".into(),
            "an" => return "ɐn".into(),
            "am" if w != "AM" && vowel.is_some() => return "ɐm".into(),
            "i" if w == "I" && !names_next => return "ˌI".into(),
            "to" => return ["tə", "tʊ", "tu"][vowel.map_or(2, |v| v as usize)].into(),
            "in" => return if vowel.is_none() { "ˈɪn" } else { "ɪn" }.into(),
            "the" => return if vowel == Some(true) { "ði" } else { "ðə" }.into(),
            _ => {}
        }
        let kind = if b.kind == Kind::Number {
            ""
        } else if low == "used" && next == "to" && !matches!(before.as_str(), "is" | "are" | "was" | "were" | "be" | "been") {
            "VBD"
        } else if matches!(before.as_str(), "to" | "will" | "would" | "can" | "could" | "should" | "shall" | "must" | "may" | "might" | "can't" | "cannot" | "won't" | "don't" | "not" | "i" | "you" | "we" | "they" | "please") {
            "VERB"
        } else if names_next {
            // "the live status", but "the close".
            if next.chars().all(char::is_alphabetic) && !next.is_empty() { "ADJ" } else { "NOUN" }
        } else {
            ""
        };
        let stress = if w == low { None } else if w == w.to_uppercase() { Some(2.0) } else { Some(0.5) };
        self.listed(w, kind, stress, vowel).unwrap_or_else(|| self.unlisted(w))
    }

    /// What the list says, with the last word's ending taken off and put back if need be.
    fn listed(&self, word: &str, kind: &str, stress: Option<f32>, vowel: Option<bool>) -> Option<String> {
        let low = word.to_lowercase();
        let ended = |w: &str, st| self.ends_in_s(w, kind, st, vowel).or_else(|| self.ends_in_ed(w, kind, st, vowel)).or_else(|| self.ends_in_ing(w, kind, st, vowel));
        let w = if word != low && self.get(word).is_none() && (self.get(&low).is_some() || ended(&low, stress).is_some()) { &low } else { word };
        if self.known(w) {
            return self.look_up(w, kind, stress, vowel);
        }
        if let Some(short) = w.strip_suffix('\'').filter(|s| self.known(s)) {
            return self.look_up(short, kind, stress, vowel);
        }
        ended(w, stress)
    }

    /// The line of a word, also when only its first letter is written differently.
    fn get(&self, word: &str) -> Option<&str> {
        let find = |w: &str| self.find(w).filter(|v| !v.starts_with('~'));
        find(word).or_else(|| {
            let first = word.chars().next().filter(|_| word.chars().count() > 1)?;
            let rest = &word[first.len_utf8()..];
            if rest != rest.to_lowercase() {
                return None;
            }
            let other = if first.is_uppercase() { first.to_lowercase().to_string() } else { first.to_uppercase().to_string() };
            find(&(other + rest))
        })
    }

    fn find(&self, word: &str) -> Option<&str> {
        let (all, want) = (self.words.as_bytes(), word.as_bytes());
        let (mut from, mut to) = (0, all.len());
        while from < to {
            let mid = (from + to) / 2;
            let start = all[..mid].iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1);
            let end = all[mid..].iter().position(|&b| b == b'\n').map_or(all.len(), |n| mid + n);
            let line = &self.words[start..end];
            let (key, value) = line.split_once('\t')?;
            match key.as_bytes().cmp(want) {
                std::cmp::Ordering::Equal => return Some(value),
                std::cmp::Ordering::Less => from = end + 1,
                std::cmp::Ordering::Greater => to = start,
            }
        }
        None
    }

    fn known(&self, w: &str) -> bool {
        let caps = |s: &str| s == s.to_uppercase();
        self.get(w).is_some() || !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphabetic()) && (w.len() == 1 || w.len() < 7 && caps(&w[1..]))
    }

    fn look_up(&self, word: &str, kind: &str, stress: Option<f32>, vowel: Option<bool>) -> Option<String> {
        let low = word.to_lowercase();
        let Some(line) = self.get(word).or_else(|| self.get(&low).filter(|_| word == word.to_uppercase())) else { return self.spell(word) };
        let mut uses = line.split(';');
        let usual = uses.next()?;
        let uses: Vec<_> = uses.filter_map(|u| u.split_once('=')).collect();
        let of = |k: &str| uses.iter().find(|u| u.0 == k).map(|u| u.1);
        let sound = of("None").filter(|_| vowel.is_none()).or_else(|| of(kind)).unwrap_or(usual);
        if sound.is_empty() { self.spell(word) } else { Some(stressed(sound, stress)) }
    }

    /// Letter by letter, with the weight on the last.
    fn spell(&self, word: &str) -> Option<String> {
        let all: String = word.chars().filter(|c| c.is_alphabetic()).map(|c| self.find(&c.to_uppercase().to_string()).map(|v| v.split(';').next().unwrap_or(v))).collect::<Option<_>>()?;
        let all = stressed(&all, Some(0.0));
        Some(match all.rfind('ˌ') {
            Some(n) => format!("{}ˈ{}", &all[..n], &all[n + 'ˌ'.len_utf8()..]),
            None => all,
        })
    }

    fn ends_in_s(&self, w: &str, kind: &str, stress: Option<f32>, vowel: Option<bool>) -> Option<String> {
        let stem = w.strip_suffix('s').filter(|_| w.len() > 2)?;
        let known = |s: &str| self.known(s);
        let stem = if !stem.ends_with('s') && known(stem) {
            stem.to_string()
        } else if let Some(s) = stem.strip_suffix('\'').or_else(|| stem.strip_suffix('e').filter(|s| w.len() > 4 && !s.ends_with('i'))).filter(|s| known(s)) {
            s.to_string()
        } else {
            stem.strip_suffix("ie").filter(|_| w.len() > 4).map(|s| format!("{s}y")).filter(|s| known(s))?
        };
        let s = self.look_up(&stem, kind, stress, vowel)?;
        let last = s.chars().last()?;
        Some(s + if "ptkfθ".contains(last) { "s" } else if "szʃʒʧʤ".contains(last) { "ᵻz" } else { "z" })
    }

    fn ends_in_ed(&self, w: &str, kind: &str, stress: Option<f32>, vowel: Option<bool>) -> Option<String> {
        let stem = w.strip_suffix('d').filter(|_| w.len() > 3)?;
        let stem = Some(stem).filter(|s| !s.ends_with('d') && self.known(s)).or_else(|| stem.strip_suffix('e').filter(|s| w.len() > 4 && !s.ends_with('e') && self.known(s)))?;
        let mut s = self.look_up(stem, kind, stress, vowel)?;
        let mut back = s.chars().rev();
        match (back.next()?, back.next()) {
            (c, _) if "pkfθʃsʧ".contains(c) => s.push('t'),
            ('d', _) => s.push_str("ᵻd"),
            ('t', Some(p)) if TAUS.contains(p) => {
                s.pop();
                s.push_str("ɾᵻd");
            }
            ('t', _) => s.push_str("ᵻd"),
            _ => s.push('d'),
        }
        Some(s)
    }

    fn ends_in_ing(&self, w: &str, kind: &str, stress: Option<f32>, vowel: Option<bool>) -> Option<String> {
        let stem = w.strip_suffix("ing").filter(|_| w.len() > 4)?;
        let twice = || {
            let b = stem.as_bytes();
            (b.len() > 2 && (b[b.len() - 1] == b[b.len() - 2] && b"bcdgklmnprstvxz".contains(&b[b.len() - 1]) || stem.ends_with("ck"))).then(|| stem[..stem.len() - 1].to_string())
        };
        let stem = Some(stem.to_string()).filter(|s| w.len() > 5 && self.known(s)).or_else(|| Some(format!("{stem}e")).filter(|s| self.known(s))).or_else(|| twice().filter(|s| self.known(s)))?;
        let mut s = self.look_up(&stem, kind, Some(stress.unwrap_or(0.5)), vowel)?;
        let mut back = s.chars().rev();
        if back.next() == Some('t') && back.next().is_some_and(|p| TAUS.contains(p)) {
            s.pop();
            s.push('ɾ');
        }
        Some(s + "ɪŋ")
    }

    fn unlisted(&self, word: &str) -> String {
        let low = word.to_lowercase();
        let (stem, s) = low.strip_suffix("'s").map_or((low.as_str(), ""), |s| (s, "z"));
        if let Some(v) = self.find(stem) {
            return v.trim_start_matches('~').split(';').next().unwrap_or("").to_string() + s;
        }
        let plain: String = word.trim_end_matches("'s").chars().map(plain).collect();
        self.guess.get_or_init(|| Guess::open(&self.folder)).as_ref().map_or_else(|| self.spell(&plain).unwrap_or_default(), |g| g.say(&plain)) + s
    }
}

/// Letters with marks become the ones without, which is all the guesser knows.
fn plain(c: char) -> char {
    const WITH: &str = "ÀÁÂÃÄÅÇÈÉÊËÌÍÎÏÑÒÓÔÕÖØÙÚÛÜÝàáâãäåçèéêëìíîïñòóôõöøùúûüýÿŁłŚśŞşŽžČčŠšĞğİıŹźŻżĆćŃńŌōŪūĀā";
    const WITHOUT: &str = "AAAAAACEEEEIIIINOOOOOOUUUUYaaaaaaceeeeiiiinoooooouuuuyyLlSsSsZzCcSsGgIiZzZzCcNnOoUuAa";
    WITH.chars().position(|w| w == c).and_then(|n| WITHOUT.chars().nth(n)).unwrap_or(c)
}

/// More or less weight on a word: below -1 takes all of it away, 2 gives the most.
fn stressed(sound: &str, by: Option<f32>) -> String {
    let Some(by) = by else { return sound.into() };
    let (strong, weak) = (sound.contains('ˈ'), sound.contains('ˌ'));
    let put = |mark: char| match sound.find(|c| VOWELS.contains(c)) {
        Some(n) => format!("{}{mark}{}", &sound[..n], &sound[n..]),
        None => sound.into(),
    };
    if by == 0.0 && strong {
        sound.replace('ˌ', "").replace('ˈ', "ˌ")
    } else if by <= 1.0 && !strong && !weak {
        put('ˌ')
    } else if by >= 1.0 && !strong && weak {
        sound.replace('ˌ', "ˈ")
    } else if by > 1.0 && !strong {
        put('ˈ')
    } else {
        sound.into()
    }
}

/// Text into words, numbers written out, and marks.
fn split(text: &str) -> Vec<Bit> {
    let text: String = text.chars().map(|c| match c { '’' | '‘' => '\'', '–' => '—', c => c }).collect();
    let mut out: Vec<Bit> = Vec::new();
    let mut open = false;
    for piece in text.split_whitespace() {
        let first = out.len();
        // Of an address, only the site is worth hearing.
        let site = piece.trim_start_matches(['"', '“', '(']);
        let site = site.strip_prefix("https://").or_else(|| site.strip_prefix("http://")).map(|s| s.trim_start_matches("www.").split(['/', '?', '#']).next().unwrap_or(""));
        let chars: Vec<char> = site.unwrap_or(piece).chars().collect();
        let mut i = 0;
        let mut money = None;
        let word = |out: &mut Vec<Bit>, t: &str, kind| out.push(Bit { text: t.into(), kind, space: true });
        while i < chars.len() {
            let (c, start) = (chars[i], i);
            let near = |n: usize, f: fn(&char) -> bool| chars.get(n).is_some_and(f);
            i += 1;
            if c.is_alphabetic() {
                while near(i, |c| c.is_alphabetic()) || near(i, |&c| c == '\'') && near(i + 1, |c| c.is_alphabetic()) {
                    // "DeepDive", "PDFReader", but "PDFs" and "iPhone" stay whole.
                    let (a, b) = (chars[i - 1], chars[i]);
                    if b.is_uppercase() && (a.is_lowercase() && i - start > 1 || a.is_uppercase() && near(i + 1, |c| c.is_lowercase()) && near(i + 2, |c| c.is_lowercase())) {
                        break;
                    }
                    i += 1;
                }
                let w: String = chars[start..i].iter().collect();
                match SHORT.iter().find(|s| s.0 == w.to_lowercase()) {
                    Some((_, long)) => long.split(' ').for_each(|w| word(&mut out, w, Kind::Word)),
                    None => word(&mut out, &w, Kind::Word),
                }
            } else if c.is_ascii_digit() {
                while near(i, |c| c.is_ascii_digit()) || near(i, |&c| c == '.' || c == ',') && near(i + 1, |c| c.is_ascii_digit()) {
                    i += 1;
                }
                let n: String = chars[start..i].iter().collect();
                let end: String = chars[i..].iter().take_while(|c| c.is_ascii_lowercase()).collect();
                let place = matches!(end.as_str(), "st" | "nd" | "rd" | "th");
                if place {
                    i += 2;
                }
                let said = number(&n, place);
                let one = said == "one";
                said.split(' ').for_each(|w| word(&mut out, w, Kind::Number));
                if let Some(unit) = money.take() {
                    word(&mut out, &format!("{unit}{}", if one || unit == "rupees" { "" } else { "s" }), Kind::Word);
                }
            } else if PAUSES.contains(c) || c == '(' || c == ')' {
                let inside = start > 0 && near(i, |c| c.is_alphanumeric());
                match c {
                    '.' if inside => word(&mut out, "dot", Kind::Word),
                    ':' if inside => {}
                    _ => out.push(Bit { text: c.into(), kind: Kind::Mark, space: c == '(' }),
                }
            } else {
                match c {
                    '"' | '“' | '”' => {
                        open = c == '“' || c == '"' && !open;
                        out.push(Bit { text: if open { '“' } else { '”' }.into(), kind: Kind::Mark, space: open });
                    }
                    '-' if start == 0 && near(i, |c| c.is_ascii_digit()) => word(&mut out, "minus", Kind::Word),
                    '-' if chars.len() == 1 => out.push(Bit { text: "—".into(), kind: Kind::Mark, space: true }),
                    '%' => word(&mut out, "percent", Kind::Word),
                    '&' => word(&mut out, "and", Kind::Word),
                    '+' => word(&mut out, "plus", Kind::Word),
                    '@' => word(&mut out, "at", Kind::Word),
                    '=' => word(&mut out, "equals", Kind::Word),
                    '$' => money = Some("dollar"),
                    '£' => money = Some("pound"),
                    '€' => money = Some("euro"),
                    '₹' => money = Some("rupees"),
                    _ => {}
                }
            }
        }
        // No gap after an opening mark.
        if let Some(n) = (first > 0).then(|| first).filter(|&n| n < out.len() && matches!(out[n - 1].text.as_str(), "“" | "(")) {
            out[n].space = false;
        }
        for n in first + 1..out.len() {
            if matches!(out[n - 1].text.as_str(), "“" | "(") {
                out[n].space = false;
            }
        }
    }
    out
}

fn number(n: &str, place: bool) -> String {
    let digits = |s: &str| s.bytes().map(|b| ONES[(b - b'0') as usize]).collect::<Vec<_>>().join(" ");
    let parts: Vec<&str> = n.split('.').collect();
    if let [whole, rest] = parts[..] {
        return format!("{} point {}", number(whole, false), digits(&rest.replace(',', "")));
    } else if parts.len() > 2 {
        return parts.iter().map(|p| number(p, false)).collect::<Vec<_>>().join(" point ");
    }
    let plain = n.replace(',', "");
    let Some(v) = plain.parse::<u64>().ok().filter(|_| plain.len() < 13) else { return digits(&plain) };
    if place {
        let s = count(v);
        let (head, last) = s.rsplit_once(' ').map_or(("", s.as_str()), |(h, l)| (h, l));
        let last = match last {
            "one" => "first".into(),
            "two" => "second".into(),
            "three" => "third".into(),
            "five" => "fifth".into(),
            "eight" => "eighth".into(),
            "nine" => "ninth".into(),
            "twelve" => "twelfth".into(),
            l => l.strip_suffix('y').map_or_else(|| format!("{l}th"), |l| format!("{l}ieth")),
        };
        return format!("{head} {last}").trim().into();
    }
    // Train, order and phone numbers are read digit by digit; an amount this long comes with commas.
    if plain == n && (n.len() > 4 || n.len() > 1 && n.starts_with('0')) {
        return digits(n);
    }
    if plain == n && n.len() == 4 && v % 1000 > 9 {
        let (a, b) = (v / 100, v % 100);
        return match b {
            0 => format!("{} hundred", count(a)),
            1..=9 => format!("{} oh {}", count(a), count(b)),
            _ => format!("{} {}", count(a), count(b)),
        };
    }
    count(v)
}

const ONES: [&str; 20] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen",
    "seventeen", "eighteen", "nineteen",
];
const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];

fn count(n: u64) -> String {
    let and = |head: String, rest: u64| if rest == 0 { head } else { format!("{head} {}", count(rest)) };
    match n {
        0..=19 => ONES[n as usize].into(),
        20..=99 => and(TENS[(n / 10) as usize].into(), n % 10),
        100..=999 => and(format!("{} hundred", count(n / 100)), n % 100),
        1000..=999_999 => and(format!("{} thousand", count(n / 1000)), n % 1000),
        1_000_000..=999_999_999 => and(format!("{} million", count(n / 1_000_000)), n % 1_000_000),
        _ => and(format!("{} billion", count(n / 1_000_000_000)), n % 1_000_000_000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(t: &str) -> String {
        split(t).iter().map(|b| if b.space { format!(" {}", b.text) } else { b.text.clone() }).collect::<String>().trim().into()
    }

    #[test]
    fn text_is_written_out() {
        assert_eq!(read("Train 12533 is 3.5 hours late."), "Train one two five three three is three point five hours late.");
        assert_eq!(read("Press Ctrl+S in DeepDive?"), "Press control plus S in Deep Dive?");
        assert_eq!(read("Volume is 30%, at 11:30"), "Volume is thirty percent, at eleven thirty");
        assert_eq!(read("Open notepad.exe"), "Open notepad dot E X E");
        assert_eq!(read("See https://www.google.com/search?q=x now"), "See google dot com now");
        assert_eq!(read("Press \"Save as\" (now)"), "Press “Save as” (now)");
        assert_eq!(read("$1,250 or $1 or -5"), "one thousand two hundred fifty dollars or one dollar or minus five");
        assert_eq!(read("the 21st, 3rd, 12th and 40th of 2026, 2005, 1900"), "the twenty first, third, twelfth and fortieth of twenty twenty six, two thousand five, nineteen hundred");
        assert_eq!(read("007 v1.2.3"), "zero zero seven v one point two point three");
    }

    fn sayer() -> Option<Sayer> {
        Sayer::open(&crate::kitten::folder()?)
    }

    #[test]
    fn sentences_become_sounds() {
        let Some(s) = sayer() else { return eprintln!("skipped: the voices are not here") };
        let say = |t: &str| s.sounds(t).join("|");
        assert_eq!(say("The window is open."), "ðə wˈɪndO ɪz ˈOpᵊn.");
        assert_eq!(say("I used to open the app."), "ˌI jˈust tʊ ˈOpᵊn ði ˈæp.");
        // Which "live", "close" and "record" depends on the word before.
        assert_eq!(say("the live status"), "ðə lˈIv stˈATəs");
        assert_eq!(say("I live"), "ˌI lˈɪv");
        assert_eq!(say("to close it"), "tə klˈOz ɪt");
        assert_eq!(say("NTES"), "ˌɛntˌiˌiˈɛs");
        assert_eq!(say("searched, stopping, buttons, boxes"), "sˈɜɹʧt, stˈɑpɪŋ, bˈʌtnz, bˈɑksᵻz");
        assert!(say("मौसम कैसा है").is_empty() && say("...").is_empty());
    }

    #[test]
    fn every_sound_is_one_the_voice_knows() {
        let Some(s) = sayer() else { return };
        let vocab = std::fs::read_to_string(crate::kitten::folder().unwrap().join("vocab.json")).unwrap();
        let vocab: std::collections::HashMap<String, i64> = serde_json::from_str(&vocab).unwrap();
        for t in ["Would search Google for “the live status for train 12533 on NTES”.", "Kanhaiya's café — Zürich, naïve Søren?", "ALL CAPS HELLO AbsolutelyUnknownWordz xqz"] {
            for p in s.sounds(t) {
                assert!(p.chars().all(|c| vocab.contains_key(&c.to_string())), "{p}");
            }
        }
    }

    #[test]
    fn unknown_words_are_guessed() {
        let Some(s) = sayer() else { return };
        // The first guess is the one its makers give as an example of a wrong one, so the network runs as theirs does.
        let g = Guess::open(&s.folder).unwrap();
        assert_eq!((g.say("Kevin").as_str(), g.say("Klein").as_str()), ("kˈAvɪn", "klˈAn"));
        assert!(s.sounds("Kevin")[0].starts_with("kˈɛv"), "names come from the list instead");
        assert_eq!(g.say(""), "");
    }
}
