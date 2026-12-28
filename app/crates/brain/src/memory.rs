//! What the person taught: phrases, corrections and routines. Kept as readable files in DeepDive's own folder and read
//! afresh each time, so another DeepDive or a text editor can change them. A damaged file is an error, never replaced.

use crate::choose::label;
use crate::steps::{unquote, Kind, Step};
use crate::words::{key, lead, tail};
use deepdive_types::{Click, Element, Role};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Phrase {
    pub phrase: String,
    pub request: String,
    /// Empty means everywhere.
    #[serde(default)]
    pub app: String,
}

/// "In this app, these words mean this control." Names only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Learned {
    pub app: String,
    pub said: String,
    pub control: String,
    pub role: Role,
}

/// Something the person wants DeepDive to do with its own memory rather than on screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Teach(Phrase),
    ForgetPhrase(String),
    ForgetThat,
    SaveAs(String),
    DeleteRoutine(String),
    ListRoutines,
    ListPhrases,
}

pub fn order(request: &str) -> Option<Order> {
    let s = request.trim().trim_end_matches(['.', '!', '?']).trim_end();
    let s = lead(s, &["please", "can you", "could you"]).map_or(s, |(_, r)| r);
    let name = |r: &str| Some(unquote(r).trim().to_string()).filter(|n| !key(n).is_empty() && n.len() <= 60 && !n.contains(['[', ']', '\n']));
    match key(s).as_str() {
        "forget that" | "forget it" => return Some(Order::ForgetThat),
        "list routines" | "list my routines" | "show routines" | "show my routines" | "my routines" | "what routines do i have" | "what are my routines" => return Some(Order::ListRoutines),
        "list phrases" | "list my phrases" | "show my phrases" | "my phrases" | "what phrases do i have" => return Some(Order::ListPhrases),
        _ => {}
    }
    if let Some((_, r)) = lead(s, &["save that as", "remember that as", "save those steps as", "save these steps as"]) {
        let r = lead(r, &["a routine called", "the routine", "a routine named", "routine"]).map_or(r, |(_, r)| r);
        // "save that as report.txt" is about a file.
        return name(r).filter(|n| !n.contains(['.', '\\', '/'])).map(Order::SaveAs);
    }
    if let Some((_, r)) = lead(s, &["delete the routine", "delete routine", "delete my routine", "remove the routine", "remove routine", "forget the routine", "forget routine"]) {
        return name(r).map(Order::DeleteRoutine);
    }
    if let Some((_, r)) = lead(s, &["forget the phrase", "forget phrase", "forget my phrase"]) {
        return name(r).map(Order::ForgetPhrase);
    }
    let (_, r) = lead(s, &["when i say", "whenever i say", "if i say"])?;
    let close = match r.chars().next()? {
        '"' => Some('"'),
        '\u{201C}' => Some('\u{201D}'),
        '\'' => Some('\''),
        _ => None,
    };
    let (phrase, rest) = match close {
        Some(c) => {
            let open = r.chars().next().map_or(0, char::len_utf8);
            let end = open + r[open..].find(c)?;
            (&r[open..end], r[end + c.len_utf8()..].trim_start())
        }
        None => {
            let at = r.find(',')?;
            (&r[..at], &r[at..])
        }
    };
    let (app, rest) = match lead(rest, &["in"]) {
        Some((_, r)) => r.split_once(',').map(|(a, b)| (a.trim(), b))?,
        None => ("", rest),
    };
    let rest = rest.trim_start_matches([',', ' ']);
    let request = lead(rest, &["it means", "i mean", "do", "that means", "then"]).map_or(rest, |(_, r)| r).trim_start_matches([',', ' ']);
    if key(phrase).is_empty() || request.is_empty() {
        return None;
    }
    Some(Order::Teach(Phrase { phrase: phrase.trim().into(), request: request.into(), app: app.into() }))
}

pub struct Memory {
    home: PathBuf,
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    let new = path.with_extension("new");
    let go = || {
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
        std::fs::write(&new, text)?;
        std::fs::rename(&new, path)
    };
    go().map_err(|e| format!("{} could not be saved: {e}", path.display()))
}

fn read(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{} could not be read: {e}", path.display())),
    }
}

/// Only one part of DeepDive changes these files at a time.
static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl Memory {
    pub fn new(home: PathBuf) -> Self {
        Self { home }
    }

    fn list<T: DeserializeOwned>(&self, file: &str) -> Result<Vec<T>, String> {
        let path = self.home.join(file);
        let text = read(&path)?;
        if text.trim().is_empty() {
            return Ok(vec![]);
        }
        serde_json::from_str(&text).map_err(|e| format!("{} has a mistake in it: {e}", path.display()))
    }

    /// Reads, changes and writes a list; returns whether anything changed.
    fn change<T: DeserializeOwned + Serialize + PartialEq + Clone>(&self, file: &str, how: impl FnOnce(&mut Vec<T>)) -> Result<bool, String> {
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let old: Vec<T> = self.list(file)?;
        let mut new = old.clone();
        how(&mut new);
        if new != old {
            write(&self.home.join(file), &serde_json::to_string_pretty(&new).map_err(|e| e.to_string())?)?;
        }
        Ok(new != old)
    }

    pub fn phrases(&self) -> Result<Vec<Phrase>, String> {
        self.list("phrases.json")
    }

    pub fn teach(&self, p: Phrase) -> Result<(), String> {
        self.change("phrases.json", |all: &mut Vec<Phrase>| {
            all.retain(|i| (key(&i.phrase), i.app.to_lowercase()) != (key(&p.phrase), p.app.to_lowercase()));
            all.push(p);
        })
        .map(drop)
    }

    /// Forgets it everywhere, in every app.
    pub fn forget(&self, phrase: &str) -> Result<bool, String> {
        self.change("phrases.json", |all: &mut Vec<Phrase>| all.retain(|i| key(&i.phrase) != key(phrase)))
    }

    /// What `said` stands for here; a phrase for this app wins over a general one.
    pub fn meaning(&self, said: &str, app: &str) -> Result<Option<String>, String> {
        let said = key(said);
        let hits = self.phrases()?.into_iter().filter(|i| key(&i.phrase) == said && (i.app.is_empty() || i.app.eq_ignore_ascii_case(app)));
        Ok(hits.max_by_key(|i| !i.app.is_empty()).map(|i| i.request))
    }

    pub fn learn(&self, l: Learned) -> Result<(), String> {
        self.change("learned.json", |all: &mut Vec<Learned>| {
            all.retain(|i| (&i.said, i.app.to_lowercase()) != (&l.said, l.app.to_lowercase()));
            all.push(l);
        })
        .map(drop)
    }

    pub fn learned(&self, said: &str, app: &str) -> Result<Option<Learned>, String> {
        Ok(self.list::<Learned>("learned.json")?.into_iter().find(|i| i.said == said && i.app.eq_ignore_ascii_case(app)))
    }

    pub fn unlearn(&self, l: &Learned) -> Result<bool, String> {
        self.change("learned.json", |all: &mut Vec<Learned>| all.retain(|i| i != l))
    }

    /// Routines are kept as text: a name in square brackets, then one step on each line.
    pub fn routines(&self) -> Result<Vec<(String, Vec<String>)>, String> {
        let mut out: Vec<(String, Vec<String>)> = vec![];
        for line in read(&self.home.join("routines.txt"))?.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                out.push((name.trim().into(), vec![]));
            } else if let Some(last) = out.last_mut() {
                last.1.push(line.into());
            }
        }
        Ok(out)
    }

    /// The routine a request names: "morning setup", "run my morning setup routine".
    pub fn routine(&self, said: &str) -> Result<Option<(String, Vec<String>)>, String> {
        let s = said.trim().trim_end_matches(['.', '!']);
        let bare = lead(s, &["run", "do", "start", "play"]).map_or(s, |(_, r)| r);
        let bare = lead(bare, &["my", "the"]).map_or(bare, |(_, r)| r);
        let bare = lead(bare, &["routine"]).map_or(bare, |(_, r)| r);
        let bare = tail(bare, &["routine"]).map_or(bare, |(r, _)| r);
        let (whole, bare) = (key(s), key(unquote(bare)));
        Ok(self.routines()?.into_iter().find(|(name, _)| key(name) == whole || key(name) == bare))
    }

    /// Removes a routine and, when there are steps, writes it anew. Every other line of the file stays as it is.
    fn put(&self, name: &str, steps: &[String]) -> Result<bool, String> {
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let path = self.home.join("routines.txt");
        let (mut out, mut inside, mut had) = (String::new(), false, false);
        for line in read(&path)?.lines() {
            if let Some(n) = line.trim().strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                inside = key(n) == key(name);
                had |= inside;
            }
            if !inside {
                out += line;
                out.push('\n');
            }
        }
        if steps.is_empty() && !had {
            return Ok(false);
        }
        if out.is_empty() {
            out = "# DeepDive routines: a name in square brackets, then one step on each line.\n".into();
        }
        if !steps.is_empty() {
            out += &format!("\n[{name}]\n{}\n", steps.join("\n"));
        }
        write(&path, &out)?;
        Ok(had)
    }

    pub fn save_routine(&self, name: &str, steps: &[String]) -> Result<bool, String> {
        self.put(name, steps)
    }
    pub fn delete_routine(&self, name: &str) -> Result<bool, String> {
        self.put(name, &[])
    }
}

/// Puts `s` in whichever quotation marks it does not contain.
fn quote(s: &str) -> Option<String> {
    if s.contains(['\n', '\r']) {
        None
    } else if !s.contains('"') {
        Some(format!("\"{s}\""))
    } else {
        (!s.contains(['\u{201C}', '\u{201D}'])).then(|| format!("\u{201C}{s}\u{201D}"))
    }
}

/// One finished step written so that it can be read, edited and run again. `None` when it cannot be.
pub fn as_line(step: &Step, el: Option<&Element>) -> Option<String> {
    let named = |e: &Element| {
        let kind = match e.role {
            Role::Button => " button",
            Role::Checkbox => " checkbox",
            Role::MenuItem => " menu",
            Role::Tab => " tab",
            Role::Link => " link",
            Role::ListItem | Role::TreeItem => " item",
            Role::Slider => " slider",
            Role::Field | Role::Document | Role::Dropdown => " field",
            _ => "",
        };
        let name = label(e).replace(['"', '\u{201C}', '\u{201D}'], " ");
        (!key(&name).is_empty()).then(|| format!("\"{}\"{kind}", name.trim()))
    };
    Some(match step.kind {
        Kind::Press => {
            let verb = match (step.click, step.on) {
                (Click::Right, _) => "right click",
                (Click::Double, _) => "double click",
                (_, Some(true)) => "check",
                (_, Some(false)) => "uncheck",
                _ => "click",
            };
            format!("{verb} {}", named(el?)?)
        }
        Kind::Type => match named(el?) {
            Some(name) => format!("type {} into {name}", quote(&step.text)?),
            None => format!("type {}", quote(&step.text)?),
        },
        Kind::Open => format!("open {}", quote(&step.target)?),
        Kind::Switch => format!("switch to {}", quote(&step.target)?),
        Kind::Scroll => format!("scroll {} {}", if step.notches < 0 { "up" } else { "down" }, step.notches.unsigned_abs()),
        Kind::Keys if step.times > 1 => format!("scroll {} {} pages", step.keys.strip_prefix("page")?, step.times),
        Kind::Keys => format!("press {}", step.keys),
        Kind::Wait => format!("wait {} seconds", step.seconds),
        Kind::Until | Kind::Check | Kind::Web | Kind::System | Kind::Frame | Kind::Find | Kind::Know => step.raw.clone(),
        Kind::Again | Kind::Undo | Kind::File => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::choose::{by_words, candidates, Pick};
    use crate::fake::{el, folder};
    use crate::steps::parse;

    #[test]
    fn taught_phrases() {
        let dir = folder();
        let m = Memory::new(dir.path());
        let p = |phrase: &str, request: &str, app: &str| Phrase { phrase: phrase.into(), request: request.into(), app: app.into() };
        m.teach(p("make it loud", "click Bold", "")).unwrap();
        m.teach(p("make it loud", "click Send", "Mail")).unwrap();
        m.teach(p("Make it LOUD", "click Bold", "")).unwrap();
        assert_eq!(m.phrases().unwrap().len(), 2);
        assert_eq!(m.meaning("Make it LOUD!", "notepad").unwrap().unwrap(), "click Bold");
        assert_eq!(m.meaning("make it loud", "mail").unwrap().unwrap(), "click Send");
        assert!(m.forget("make it loud").unwrap() && !m.forget("make it loud").unwrap());
        // The file the Python version wrote.
        std::fs::write(dir.path().join("phrases.json"), r#"[{"phrase":"a","request":"b","app":""}]"#).unwrap();
        assert_eq!(m.meaning("A", "x").unwrap().unwrap(), "b");
        // A damaged file is reported and left alone.
        std::fs::write(dir.path().join("phrases.json"), "[{").unwrap();
        assert!(m.teach(p("a", "b", "")).is_err());
        assert_eq!(std::fs::read_to_string(dir.path().join("phrases.json")).unwrap(), "[{");
    }

    #[test]
    fn orders() {
        let teach = |phrase: &str, request: &str, app: &str| Some(Order::Teach(Phrase { phrase: phrase.into(), request: request.into(), app: app.into() }));
        for (said, want) in [
            ("save that as morning setup", Some(Order::SaveAs("morning setup".into()))),
            ("Save that as a routine called \"Morning\".", Some(Order::SaveAs("Morning".into()))),
            ("save that as report.txt", None),
            ("save this as morning", None),
            ("delete the routine morning setup", Some(Order::DeleteRoutine("morning setup".into()))),
            ("forget that", Some(Order::ForgetThat)),
            ("what routines do I have?", Some(Order::ListRoutines)),
            ("when I say \"make it loud\", click Bold then click Italic", teach("make it loud", "click Bold then click Italic", "")),
            ("when I say make it loud in Mail, click Bold", teach("make it loud in Mail", "click Bold", "")),
            ("when I say \"loud\" in Mail, it means click Bold", teach("loud", "click Bold", "Mail")),
            ("when I say \"loud\"", None),
            ("click Save", None),
        ] {
            assert_eq!(order(said), want, "{said}");
        }
    }

    #[test]
    fn routines_are_text_and_run_by_name() {
        let dir = folder();
        let m = Memory::new(dir.path());
        assert!(!m.save_routine("Morning setup", &["open \"Notepad\"".into(), "click \"Bold\" button".into()]).unwrap());
        m.save_routine("evening", &["press ctrl+s".into()]).unwrap();
        for said in ["morning setup", "run my morning setup", "Start the \"morning setup\" routine.", "run routine morning setup"] {
            assert_eq!(m.routine(said).unwrap().expect(said).1.len(), 2);
        }
        assert_eq!(m.routine("morning").unwrap(), None);
        let text = std::fs::read_to_string(dir.path().join("routines.txt")).unwrap();
        assert!(text.contains("[Morning setup]\nopen \"Notepad\"\nclick \"Bold\" button\n"), "{text}");
        assert!(m.save_routine("MORNING setup", &["wait 1 seconds".into()]).unwrap());
        assert_eq!(m.routine("morning setup").unwrap().unwrap().1, ["wait 1 seconds"]);
        assert!(m.delete_routine("morning setup").unwrap() && !m.delete_routine("morning setup").unwrap());
        assert_eq!(m.routines().unwrap().len(), 1);
    }

    #[test]
    fn a_saved_step_means_the_same_when_read_back() {
        let els = [el(1, Role::Button, "Save \"all\" & go"), el(2, Role::MenuItem, "Save"), el(3, Role::Field, "Title"), el(4, Role::Checkbox, "Dark theme"), el(5, Role::ListItem, "Undo")];
        for (raw, e) in [
            ("click it", 0), ("right click it", 1), ("type \"say 'x' and then \u{e9}\" in it", 2), ("type a \"b\" c in it", 2), ("turn on it", 3), ("double click it", 4),
        ] {
            let step = parse(raw);
            let line = as_line(&step, Some(&els[e])).unwrap();
            assert_eq!(crate::steps::split(&line), std::slice::from_ref(&line));
            let back = parse(&line);
            assert_eq!((back.kind, &back.text, back.click, back.on), (step.kind, &step.text, step.click, step.on), "{line}");
            match by_words(&back, &candidates(&back, &els)) {
                Pick::One { element, .. } => assert_eq!(element.id, els[e].id, "{line}"),
                other => panic!("{line}: {other:?}"),
            }
        }
        for raw in ["open Notepad", "switch to Inbox", "scroll up 4", "press ctrl+s", "scroll down three pages", "wait 2", "wait until Save is enabled"] {
            let step = parse(raw);
            let back = parse(&as_line(&step, None).unwrap());
            assert_eq!((back.kind, back.target == step.target || step.kind == Kind::Keys, &back.keys, back.times, back.notches, back.seconds, &back.cond), (step.kind, true, &step.keys, step.times, step.notches, step.seconds, &step.cond), "{raw}");
        }
        assert_eq!(as_line(&parse("type \"a\nb\" in it"), Some(&els[2])), None);
    }
}
