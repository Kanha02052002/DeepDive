//! Conditions a person can wait for or check, read from the names and states of controls. No model has a say.

use crate::choose::{self, label};
use crate::safety;
use crate::steps::{seconds, unquote, Step};
use crate::words::{has_run, lead, tail, tame, without_article, words};
use deepdive_types::{Element, Role, ScreenError, Snapshot};

#[derive(Clone, Debug, PartialEq)]
pub enum Cond {
    Enabled(String, bool),
    On(String, bool),
    Shows(String),
    Gone(String),
    Says(String, String),
    /// Something with an end, such as a download.
    Finishes(String),
    /// The window itself has settled.
    Loaded,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Now {
    Yes(String),
    NotYet(String),
    /// It ended badly, so waiting longer is pointless.
    Failed(String),
    /// What is on screen cannot answer this.
    Unreadable(String),
}

const ENABLED: &[&str] = &["is enabled", "is available", "is active", "is ready", "is clickable", "becomes enabled", "becomes available", "gets enabled", "becomes active", "to be enabled", "to be available", "to become available", "to become active"];
const DISABLED: &[&str] = &["is disabled", "is greyed out", "is grayed out", "is unavailable", "is not enabled", "isn't enabled", "is not available", "is not active", "becomes disabled", "gets disabled"];
const ON: &[&str] = &["is checked", "is ticked", "is on", "is selected", "is turned on", "is switched on"];
const OFF: &[&str] = &["is unchecked", "is unticked", "is off", "is turned off", "is switched off", "is not checked", "is not ticked", "is not selected", "isn't checked", "is not on"];
const GONE: &[&str] = &["disappears", "goes away", "is gone", "vanishes", "closes", "is closed", "is not visible", "isn't visible", "is not there", "isn't there", "is hidden", "has gone", "to disappear", "to go away", "to close", "to vanish"];
const SHOWS: &[&str] = &["appears", "shows up", "is visible", "is there", "is shown", "is showing", "exists", "is open", "opens", "pops up", "comes up", "is on screen", "to appear", "to show up", "to pop up", "to come up", "to be visible", "to be there", "to open"];
const FINISHES: &[&str] = &[
    "has finished", "is finished", "finishes", "finished", "has completed", "is completed", "is complete", "completes", "completed", "complete", "is done", "are done", "gets done", "done",
    "is over", "ends", "has ended", "finish", "are finished", "have finished", "are complete",
];
const SAYS: &[&str] = &["says", "shows", "reads", "contains", "is showing", "displays", "equals"];

/// Splits off "within 30 seconds" and the like.
pub fn time_limit(s: &str) -> (&str, Option<f32>) {
    for joint in [" within ", " for up to ", " in under ", " for at most "] {
        if let Some(at) = s.to_ascii_lowercase().rfind(joint) {
            if let Some(t) = seconds(&s[at + joint.len()..]) {
                return (s[..at].trim_end(), Some(t));
            }
        }
    }
    (s, None)
}

pub fn parse(s: &str) -> Option<Cond> {
    let s = s.trim().trim_end_matches(['.', '!', '?']);
    if s.is_empty() {
        return None;
    }
    let name = |s: &str| unquote(without_article(s)).to_string();
    let ends = |with| tail(s, with).map(|(r, _)| r).filter(|r| !r.is_empty());
    // "Status says Export finished": what it says may itself end like another kind of condition.
    if let Some((left, right)) = (1..s.len()).filter(|i| s.is_char_boundary(*i) && s[..*i].ends_with(' ')).find_map(|i| {
        let (_, right) = lead(&s[i..], SAYS)?;
        (!right.is_empty() && tail(right, &["up"]).is_none_or(|(r, _)| !r.is_empty())).then(|| (s[..i].trim(), right))
    }) {
        return Some(Cond::Says(name(left), unquote(right).into()));
    }
    if tail(s, &["is ready", "is loaded", "has loaded", "loads", "finishes loading", "has finished loading", "is settled", "to load", "to finish loading", "to be ready", "to settle"])
        .is_some_and(|(r, _)| ["page", "window", "app", "screen", "it", "program", "everything"].iter().any(|w| without_article(r).eq_ignore_ascii_case(w)))
    {
        return Some(Cond::Loaded);
    }
    Some(if let Some(r) = ends(DISABLED) {
        Cond::Enabled(name(r), false)
    } else if let Some(r) = ends(ENABLED) {
        Cond::Enabled(name(r), true)
    } else if let Some(r) = ends(OFF) {
        Cond::On(name(r), false)
    } else if let Some(r) = ends(ON) {
        Cond::On(name(r), true)
    } else if let Some(r) = ends(GONE) {
        Cond::Gone(name(r))
    } else if let Some(r) = ends(SHOWS) {
        Cond::Shows(name(r))
    } else if let Some(r) = ends(FINISHES) {
        Cond::Finishes(name(tail(r, &["to"]).map_or(r, |(r, _)| r)))
    } else {
        Cond::Shows(name(s))
    })
}

impl std::fmt::Display for Cond {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let is = |b: &bool, yes: &'static str, no: &'static str| if *b { yes } else { no };
        match self {
            Self::Enabled(n, b) => write!(f, "\"{n}\" is {}", is(b, "available", "unavailable")),
            Self::On(n, b) => write!(f, "\"{n}\" is {}", is(b, "on", "off")),
            Self::Shows(n) => write!(f, "\"{n}\" is on screen"),
            Self::Gone(n) => write!(f, "\"{n}\" is gone"),
            Self::Says(n, t) => write!(f, "\"{n}\" says \"{t}\""),
            Self::Finishes(n) => write!(f, "\"{n}\" has finished"),
            Self::Loaded => write!(f, "the window has loaded"),
        }
    }
}

/// Everything on screen whose name includes these words. Password fields never take part.
fn named<'a>(name: &str, snap: &'a Snapshot) -> Vec<&'a Element> {
    let want = words(name);
    snap.elements.iter().filter(|e| !e.password && has_run(&words(&label(e)), &want)).collect()
}

/// The one control a condition is about, or why there is not one.
fn control<'a>(name: &str, snap: &'a Snapshot) -> Result<&'a Element, Now> {
    let step = Step::press(name, name);
    let pool: Vec<&Element> = snap.elements.iter().filter(|e| !e.password && !matches!(e.role, Role::Text | Role::Other)).collect();
    match choose::exact_any(&step, &pool).as_slice() {
        [one] => Ok(one),
        [] => Err(Now::NotYet(format!("\"{}\" is not on screen", tame(name, 60)))),
        many => Err(Now::Unreadable(format!("{} controls are called \"{}\", so it is not clear which one is meant", many.len(), tame(name, 60)))),
    }
}

const ENDED: &[&str] = &["complete", "completed", "finished", "done", "succeeded", "successful", "successfully", "saved", "ready"];
const BROKE: &[&str] = &["failed", "failure", "error", "cancelled", "canceled", "aborted", "couldn", "unsuccessful", "interrupted"];
const NOT: &[&str] = &["not", "incomplete", "isn", "hasn", "until", "when", "waiting", "almost"];

/// "download" also matches "Downloading" and "Downloaded".
fn same_stem(a: &str, b: &str) -> bool {
    fn stem(w: &str) -> &str {
        ["ing", "ed", "es", "s", "e"].iter().find_map(|e| w.strip_suffix(e).filter(|r| r.len() >= 3)).unwrap_or(w)
    }
    stem(a) == stem(b)
}

/// "40%" or "2 of 5": still going.
fn partway(name: &str) -> bool {
    let percent = name.find('%').map(|at| name[..at].trim_end().rsplit(|c: char| !(c.is_ascii_digit() || c == '.')).next().unwrap_or("").parse::<f32>());
    let w = words(name);
    let count = w.windows(3).any(|t| matches!((t[0].parse::<u64>(), t[1].as_str(), t[2].parse::<u64>()), (Ok(a), "of", Ok(b)) if a < b));
    count || matches!(percent, Some(Ok(p)) if p < 100.0)
}

fn finishes(what: &str, snap: &Snapshot) -> Now {
    let topic = words(what);
    let mut seen = None;
    for e in snap.elements.iter().filter(|e| !e.password) {
        let name = label(e);
        let have = words(&name);
        if topic.is_empty() || !topic.iter().all(|t| have.iter().any(|h| same_stem(t, h))) {
            continue;
        }
        let any = |list: &[&str]| have.iter().any(|h| list.contains(&h.as_str()));
        // "Export finished", "Exported 3 files", "Export 100%": but not "Export not finished" or "Export 40% complete".
        let past = topic.iter().any(|t| have.iter().any(|h| h.ends_with("ed") && !t.ends_with("ed") && same_stem(t, h)));
        let full = name.contains("100%") || name.contains("100 %");
        let say = format!("the screen says \"{}\"", tame(&name, 60));
        if any(BROKE) {
            return Now::Failed(say);
        }
        if (any(ENDED) || past || full) && !any(NOT) && !partway(&name) {
            return Now::Yes(say);
        }
        seen = Some(say);
    }
    Now::NotYet(seen.unwrap_or_else(|| format!("nothing on screen says that \"{}\" has finished", tame(what, 60))))
}

/// Asks the screen what a field holds. The value is only compared: it is never shown, logged or sent anywhere.
pub type Read<'a> = &'a mut dyn FnMut(&Element) -> Result<String, ScreenError>;

fn says(name: &str, text: &str, snap: &Snapshot, read: Read) -> Now {
    let want = words(text);
    // A text of signs only, such as "%", has no words to compare.
    let holds = |all: &str| if want.is_empty() { !text.trim().is_empty() && all.contains(text.trim()) } else { has_run(&words(all), &want) };
    let yes = |e: &str| Now::Yes(format!("the screen says \"{}\"", tame(e, 80)));
    if ["title", "window title", "window"].iter().any(|t| name.eq_ignore_ascii_case(t)) {
        return if holds(&snap.window.title) { Now::Yes("the window title says so".into()) } else { Now::NotYet("the window title says something else".into()) };
    }
    let short = tame(name, 60);
    let own = words(name);
    let mut places = named(name, snap);
    if places.is_empty() {
        // Said by kind: "the Name field".
        places = choose::exact_any(&Step::press(name, name), &snap.elements.iter().filter(|e| !e.password).collect::<Vec<_>>());
    }
    if places.is_empty() {
        let hidden = snap.elements.iter().any(|e| e.password && has_run(&words(&label(e)), &own));
        return if hidden { Now::Unreadable(format!("\"{short}\" is a password field, which is left to you")) } else { Now::NotYet(format!("\"{short}\" is not on screen")) };
    }
    // "Name" is not "First name" when both are there.
    if places.iter().any(|e| words(&label(e)) == own) {
        places.retain(|e| words(&label(e)) == own);
    }
    let mut fields: Vec<&Element> = vec![];
    for e in &places {
        if valued(e) {
            fields.push(e);
            continue;
        }
        let full = words(&e.name);
        // The words must be beside the name, not the name itself ("Saved" says "saved").
        let at = full.windows(own.len()).position(|w| w == own).unwrap_or(0);
        if has_run(&full[(at + own.len()).min(full.len())..], &want) || has_run(&full[..at], &want) || want.is_empty() && holds(&e.name) {
            return yes(&e.name);
        }
        // A label with its value in what comes next: beside it on the same row, or just below.
        let next = snap.elements.iter().filter(|o| o.id != e.id && !o.password && (valued(o) || matches!(o.role, Role::Text | Role::Link | Role::Button | Role::Other))).filter(|o| {
            let row = (o.rect.y - e.rect.y).abs() <= e.rect.h.max(o.rect.h) / 2;
            let below = o.rect.y >= e.rect.y && o.rect.y - e.rect.y <= e.rect.h * 2 && (o.rect.x - e.rect.x).abs() <= 24;
            row && o.rect.x > e.rect.x || !row && below
        });
        if let Some(o) = next.min_by_key(|o| ((o.rect.y - e.rect.y).abs() > e.rect.h / 2, o.rect.x - e.rect.x, o.rect.y - e.rect.y)) {
            if valued(o) {
                fields.push(o);
            } else if holds(&o.name) {
                return yes(&o.name);
            }
        }
    }
    fields.sort_by_key(|f| f.id);
    fields.dedup_by_key(|f| f.id);
    match fields[..] {
        [] => Now::NotYet(format!("\"{short}\" is there, but does not say \"{}\"", tame(text, 60))),
        [f] if safety::secret(f) => Now::Unreadable(format!("\"{short}\" looks like a place for a password or card, which is left to you")),
        [f] => match read(f) {
            Ok(value) if holds(&value) => Now::Yes(format!("\"{short}\" holds it")),
            Ok(_) => Now::NotYet(format!("\"{short}\" holds something else")),
            // It moved while being looked at; the next look settles it.
            Err(ScreenError::Stale | ScreenError::Closed) => Now::NotYet(format!("\"{short}\" changed while it was being read")),
            Err(why) => Now::Unreadable(why.to_string()),
        },
        _ => Now::Unreadable(format!("{} fields are called \"{short}\", so it is not clear which one is meant", fields.len())),
    }
}

/// Holds a value that is not its name.
fn valued(e: &Element) -> bool {
    choose::takes_text(e) || e.role == Role::Slider
}

pub fn look(cond: &Cond, snap: &Snapshot, read: Read) -> Now {
    let judge = |ok: bool, what: String| if ok { Now::Yes(what) } else { Now::NotYet(what) };
    match cond {
        Cond::Loaded => judge(!snap.elements.is_empty(), "the window has settled".into()),
        Cond::Enabled(name, want) => match control(name, snap) {
            Ok(e) => judge(e.enabled == *want, format!("\"{}\" is {}", tame(&label(e), 60), if e.enabled { "available" } else { "greyed out" })),
            Err(why) => why,
        },
        Cond::On(name, want) => match control(name, snap) {
            Ok(e) => match e.on {
                Some(on) => judge(on == *want, format!("\"{}\" is {}", tame(&label(e), 60), if on { "on" } else { "off" })),
                None => Now::Unreadable(format!("\"{}\" does not say whether it is on", tame(&label(e), 60))),
            },
            Err(why) => why,
        },
        Cond::Shows(name) => {
            let there = !named(name, snap).is_empty() || has_run(&words(&snap.window.title), &words(name));
            judge(there, format!("\"{}\" is {}on screen", tame(name, 60), if there { "" } else { "not " }))
        }
        Cond::Gone(name) => {
            let there = !named(name, snap).is_empty();
            judge(!there, format!("\"{}\" is {}", tame(name, 60), if there { "still on screen" } else { "not on screen" }))
        }
        Cond::Says(name, text) => says(name, text, snap, read),
        Cond::Finishes(what) => finishes(what, snap),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{el, snap};

    /// For what needs no reading.
    fn look(cond: &Cond, snap: &Snapshot) -> Now {
        super::look(cond, snap, &mut |_| panic!("read a field for nothing"))
    }

    #[test]
    fn conditions() {
        use Cond::*;
        let s = |s: &str| s.to_string();
        for (text, want) in [
            ("Save is enabled", Enabled(s("Save"), true)),
            ("the Save button is greyed out", Enabled(s("Save button"), false)),
            ("Export finished", Finishes(s("Export"))),
            ("the download finishes", Finishes(s("download"))),
            ("Status says saved", Says(s("Status"), s("saved"))),
            ("Status says \"Export finished\"", Says(s("Status"), s("Export finished"))),
            ("Dark theme is on", On(s("Dark theme"), true)),
            ("Loading disappears", Gone(s("Loading"))),
            ("a dialog shows up", Shows(s("dialog"))),
            ("Results", Shows(s("Results"))),
            ("the page has loaded", Loaded),
        ] {
            assert_eq!(parse(text), Some(want), "{text}");
        }
        assert_eq!(time_limit("Save is enabled within 2 minutes"), ("Save is enabled", Some(120.0)));
        assert_eq!(time_limit("it is within reach"), ("it is within reach", None));
    }

    #[test]
    fn finished_or_not() {
        for (name, want) in [
            ("Downloading report.pdf 40%", false),
            ("Download 99% complete", false),
            ("Download 100% complete", true),
            ("Download complete", true),
            ("Downloaded 3 files", true),
            ("Download not finished", false),
            ("2 of 5 downloads complete", false),
            ("Downloads", false),
            ("Upload complete", false),
        ] {
            let now = look(&Cond::Finishes("download".into()), &snap(vec![el(1, Role::Text, name)]));
            assert_eq!(matches!(now, Now::Yes(_)), want, "{name}: {now:?}");
        }
        assert!(matches!(look(&Cond::Finishes("download".into()), &snap(vec![el(1, Role::Text, "Download failed")])), Now::Failed(_)));
    }

    #[test]
    fn what_a_label_says() {
        let c = Cond::Says("Status".into(), "saved".into());
        assert!(matches!(look(&c, &snap(vec![el(1, Role::Text, "Status: Saved")])), Now::Yes(_)));
        assert!(matches!(look(&c, &snap(vec![el(1, Role::Text, "Status: unsaved")])), Now::NotYet(_)));
        let (mut a, mut b, mut far) = (el(1, Role::Text, "Status"), el(2, Role::Text, "Saved"), el(3, Role::Text, "Saved"));
        (a.rect.y, b.rect.y, b.rect.x) = (10, 10, 80);
        assert!(matches!(look(&c, &snap(vec![a.clone(), b.clone()])), Now::Yes(_)));
        (far.rect.y, b.name) = (400, "Editing".into());
        assert!(matches!(look(&c, &snap(vec![a, b, far])), Now::NotYet(_)));
        assert!(matches!(look(&Cond::Says("Saved".into(), "saved".into()), &snap(vec![el(1, Role::Text, "Saved")])), Now::NotYet(_)));
    }

    #[test]
    fn what_a_field_holds() {
        let says = |name: &str, text: &str, els: Vec<Element>, value: Result<&str, ScreenError>| {
            super::look(&Cond::Says(name.into(), text.into()), &snap(els), &mut |_| value.clone().map(String::from))
        };
        let field = |id, name: &str| el(id, Role::Field, name);
        let one = || vec![field(1, "Name")];
        assert!(matches!(says("Name", "Bob", one(), Ok("Bob Smith")), Now::Yes(_)));
        assert!(matches!(says("Name field", "Bob", one(), Ok("Bob Smith")), Now::Yes(_)));
        assert!(matches!(says("Name", "Bob", one(), Ok("Bobby")), Now::NotYet(_)));
        assert!(matches!(says("Name", "%", one(), Ok("50 %")), Now::Yes(_)));
        assert!(matches!(says("Name", "Bob", one(), Err(ScreenError::Stale)), Now::NotYet(_)));
        assert!(matches!(says("Name", "Bob", one(), Err(ScreenError::Refused("no".into()))), Now::Unreadable(_)));
        // What it really holds is not repeated.
        assert!(!format!("{:?} {:?}", says("Name", "Bob", one(), Ok("Bob Smith")), says("Name", "Al", one(), Ok("Bob Smith"))).contains("Smith"));
        // "Name" is the field called exactly that, not "First name".
        let mut read = vec![];
        super::look(&Cond::Says("Name".into(), "Bob".into()), &snap(vec![field(1, "First name"), field(2, "Name")]), &mut |e| {
            read.push(e.id);
            Ok("x".into())
        });
        assert_eq!(read, [2]);
        assert!(matches!(says("Name", "Bob", vec![field(1, "Name"), field(2, "Name")], Ok("Bob")), Now::Unreadable(_)));
        // A field without a name of its own, beside its label.
        let (mut l, mut f) = (el(1, Role::Text, "City"), field(2, ""));
        (l.rect.y, f.rect.y, f.rect.x) = (10, 10, 80);
        assert!(matches!(says("City", "Rome", vec![l, f], Ok("Rome")), Now::Yes(_)));
    }

    #[test]
    fn secrets_are_never_read() {
        for e in [Element { password: true, ..el(1, Role::Field, "Code") }, el(1, Role::Field, "Code password"), el(1, Role::Field, "Code (card number)")] {
            assert!(matches!(look(&Cond::Says("Code".into(), "1234".into()), &snap(vec![e])), Now::Unreadable(_)));
        }
    }
}
