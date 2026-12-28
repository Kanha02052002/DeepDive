//! Picks the control a step means: by its words if they settle it, else the model.

use crate::steps::{Kind, Step};
use crate::words::{ratio, tame, words};
use deepdive_types::{Element, Model, ModelError, Role};
use std::collections::HashSet;

pub const MAX_OPTIONS: usize = 20;
/// Below this the person is asked first. Measured on the 37 requests in tests/eval_model.py. Its partner, the yes-or-no
/// score of 0.2 below which a confident pick is overruled, needs the model's own probabilities, so `models` applies it
/// inside `choose` and lowers the confidence it reports.
pub const MIN_CONFIDENCE: f32 = 0.7;
const NONE: &str = "none of these";
const STOP: &[&str] = &["the", "a", "an", "to", "on", "in", "of", "for", "my", "this", "that", "it", "please"];

#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    One { element: Element, how: How },
    /// Equally exact matches: the person has to say which.
    Several(Vec<Element>),
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    Exact,
    /// The person taught this name earlier.
    Learned,
    Focused,
    OnlyOne,
    Model(f32),
    Planned,
    /// Nothing is called that, but this is spelled or named almost the same. Always asked first.
    Near,
    /// The person was shown several and said yes to this one.
    Shown,
}

impl How {
    pub fn sure(self) -> Option<f32> {
        if let Self::Model(p) = self { Some(p) } else { None }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Learned => "learned",
            Self::Focused => "focused",
            Self::OnlyOne => "only one",
            Self::Model(_) => "model",
            Self::Planned => "planned",
            Self::Near => "near",
            Self::Shown => "shown",
        }
    }
}

/// What a person would call it; icon buttons often only have help text or an id.
pub fn label(e: &Element) -> String {
    let name = [&e.name, &e.help, &e.automation_id].into_iter().find(|s| !s.trim().is_empty()).map_or("", |s| s.as_str());
    let flat: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(60).collect()
}

pub fn role_name(r: Role) -> &'static str {
    match r {
        Role::Button => "button",
        Role::Checkbox => "checkbox",
        Role::Radio => "option",
        Role::Field => "field",
        Role::Document => "document",
        Role::Dropdown => "dropdown",
        Role::ListItem | Role::TreeItem => "item",
        Role::MenuItem => "menu item",
        Role::Tab => "tab",
        Role::Link => "link",
        Role::Slider => "slider",
        Role::Text => "text",
        Role::Other => "control",
    }
}

pub fn describe(e: &Element) -> String {
    let name = label(e);
    let state = match (e.enabled, e.on) {
        (false, _) => " (greyed out)",
        (_, Some(true)) => " (on)",
        (_, Some(false)) => " (off)",
        _ => "",
    };
    if name.is_empty() { format!("{} without a name{state}", role_name(e.role)) } else { format!("{} \"{}\"{state}", role_name(e.role), tame(&name, 60)) }
}

pub fn takes_text(e: &Element) -> bool {
    matches!(e.role, Role::Field | Role::Document | Role::Dropdown)
}

fn usable(e: &Element) -> bool {
    !matches!(e.role, Role::Text | Role::Other) || e.can.press || e.can.toggle || e.can.select || e.can.expand
}

pub fn candidates<'a>(step: &Step, elements: &'a [Element]) -> Vec<&'a Element> {
    let mut seen = HashSet::new();
    elements
        .iter()
        .filter(|e| if step.kind == Kind::Type { takes_text(e) } else { usable(e) })
        .filter(|e| takes_text(e) || !label(e).is_empty())
        // The same row is often listed several times (cell, item, link): keep the first.
        .filter(|e| seen.insert((e.role, label(e), (e.rect.x, e.rect.y, e.rect.w, e.rect.h))))
        .collect()
}

/// What a word at the end says about the kind of control: `None` for no such word, `Some(&[])` for any kind.
fn role_word(w: &str) -> Option<&'static [Role]> {
    Some(match w {
        "button" => &[Role::Button],
        "checkbox" => &[Role::Checkbox],
        "menu" => &[Role::MenuItem],
        "tab" => &[Role::Tab],
        "link" => &[Role::Link],
        "field" => &[Role::Field, Role::Document, Role::Dropdown],
        "item" => &[Role::ListItem, Role::TreeItem, Role::MenuItem],
        "dropdown" | "list" => &[Role::Dropdown],
        "slider" => &[Role::Slider],
        "box" | "option" => &[],
        _ => return None,
    })
}

/// The controls whose name is exactly what was asked for: one, none, or several that fit equally well.
pub fn exact_any<'a>(step: &Step, pool: &[&'a Element]) -> Vec<&'a Element> {
    let mut several = vec![];
    for said in [&step.target, &step.other] {
        let want = words(said);
        let kind = want.last().and_then(|w| role_word(w)).filter(|_| want.len() > 1);
        for (want, roles) in [(&want[..], &[][..])].into_iter().chain(kind.map(|k| (&want[..want.len() - 1], k))) {
            let mut hits: Vec<&Element> =
                pool.iter().copied().filter(|e| !want.is_empty() && (roles.is_empty() || roles.contains(&e.role)) && words(&label(e)) == want).collect();
            // A greyed-out twin is not an equally good match.
            if hits.iter().any(|e| e.enabled) {
                hits.retain(|e| e.enabled);
            }
            if hits.len() == 1 {
                return hits;
            }
            if several.is_empty() {
                several = hits;
            }
        }
    }
    several
}

/// What the words alone settle, without a model.
pub fn by_words(step: &Step, pool: &[&Element]) -> Pick {
    let one = |e: &Element, how| Pick::One { element: e.clone(), how };
    match exact_any(step, pool).as_slice() {
        [e] => return one(e, How::Exact),
        [] => {}
        many => return Pick::Several(many.iter().map(|e| (*e).clone()).collect()),
    }
    // "7" is the button "Seven", and the other way round.
    let digits = |s: &str| words(s).iter().map(|w| crate::steps::number(w).map_or(w.clone(), |n| n.to_string())).collect::<Vec<_>>();
    let want = digits(&step.target);
    if want.iter().any(|w| w.parse::<u32>().is_ok()) {
        let same: Vec<_> = pool.iter().filter(|e| e.enabled && digits(&label(e)) == want).collect();
        if let [e] = same[..] {
            return one(e, How::Exact);
        }
    }
    if step.kind == Kind::Type && step.target.is_empty() {
        let focused: Vec<_> = pool.iter().filter(|e| e.focused).collect();
        if let [e] = focused[..] {
            return one(e, How::Focused);
        }
        if let [e] = pool {
            return one(e, How::OnlyOne);
        }
    }
    Pick::Nothing
}

/// The likeliest controls first, with how well the best one matches.
pub fn shortlist<'a>(request: &str, pool: &[&'a Element], limit: usize) -> (Vec<&'a Element>, f32) {
    let want: HashSet<String> = words(request).into_iter().filter(|w| !STOP.contains(&w.as_str())).collect();
    // Greyed-out controls would only crowd out ones that can be used. Named exactly, they are still found, before this.
    let any = pool.iter().any(|e| e.enabled);
    let mut scored: Vec<(f32, &Element)> = pool
        .iter()
        .filter(|e| e.enabled || !any)
        .map(|e| {
            let have: HashSet<String> = words(&format!("{} {} {}", e.name, e.help, e.automation_id)).into_iter().collect();
            let near = want.iter().flat_map(|a| have.iter().map(move |b| ratio(a, b))).fold(0.0, f32::max);
            (2.0 * want.intersection(&have).count() as f32 + near + if e.in_dialog { 0.5 } else { 0.0 }, *e)
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let best = scored.first().map_or(0.0, |s| s.0);
    (scored.into_iter().take(limit).map(|s| s.1).collect(), best)
}

/// Is every one of these words there?
pub fn has_all(have: &[String], want: &[String]) -> bool {
    !want.is_empty() && want.iter().all(|w| have.contains(w))
}

/// The words that name the thing: "the Save icon" is about "save".
fn naming(step: &Step) -> Vec<String> {
    const KIND: &[&str] = &["button", "icon", "checkbox", "box", "menu", "tab", "link", "field", "item", "dropdown", "list", "slider", "option", "switch", "sign", "symbol", "thing", "one", "entry"];
    let said = words(if step.other.is_empty() { &step.target } else { &step.other });
    let left: Vec<String> = said.iter().filter(|w| !STOP.contains(&w.as_str()) && !KIND.contains(&w.as_str())).cloned().collect();
    if left.is_empty() { said } else { left }
}

/// Does the control's name leave out something the person said? Then it may well be another one: "Save" for "Save changes".
pub fn another(step: &Step, e: &Element) -> bool {
    // "The thick letters" describes it, and that is what the model is for. "The Export button" is a name.
    let said = words(&step.raw);
    let named = |w: &&str| said.last().is_some_and(|l| l == w);
    if said.iter().any(|w| w == "the") && (["one", "thing"].iter().any(|w| named(&w)) || naming(step).len() > 1 && !["button", "checkbox", "menu", "tab", "link", "field", "box"].iter().any(|w| named(&w))) {
        return false;
    }
    let have = words(&format!("{} {} {}", e.name, e.help, e.automation_id));
    !naming(step).iter().all(|w| have.iter().any(|h| h == w || w.len() > 3 && ratio(w, h) >= NEAR))
}

/// How alike two names must be for one to be offered for the other: "Itallic", or "Cesaria" for "Kesariya".
const NEAR: f32 = 0.75;

/// The controls that have every word of it in their names, when there is more than one: "Save" for "Save As" and "Save All".
pub fn sharing(step: &Step, pool: &[&Element]) -> Vec<String> {
    let want = naming(step);
    let mut out: Vec<String> = vec![];
    for e in pool.iter().filter(|e| e.enabled && has_all(&words(&label(e)), &want)) {
        if !out.contains(&label(e)) {
            out.push(label(e));
        }
    }
    out
}

/// The controls whose names are closest to what was said, best first, when any is close at all.
pub fn nearest<'a>(step: &Step, pool: &[&'a Element]) -> Vec<&'a Element> {
    let want = naming(step);
    let said = want.join(" ");
    let mut near: Vec<(f32, &Element)> = pool.iter().filter(|e| e.enabled).map(|e| {
        let have = words(&label(e));
        (if has_all(&have, &want) { 1.0 } else if said.len() > 3 { ratio(&said, &have.join(" ")) } else { 0.0 }, *e)
    }).filter(|n| n.0 >= NEAR).collect();
    near.sort_by(|a, b| b.0.total_cmp(&a.0));
    let best = near.first().map_or(0.0, |n| n.0);
    near.into_iter().filter(|n| n.0 > best - 0.08).map(|n| n.1).collect()
}

/// Does the control have any telling word of the request in its name?
pub fn shares(request: &str, e: &Element) -> bool {
    const VERBS: &[&str] = &["go", "goto", "open", "launch", "start", "show", "me", "visit", "browse", "navigate", "take", "bring", "pull", "up", "load", "play", "watch", "find", "look", "search", "close", "and", "then", "get", "make", "do", "give", "need", "want", "help", "ready", "some", "good"];
    let have = words(&format!("{} {}", e.name, e.help));
    let said = words(request);
    let telling: Vec<&String> = said.iter().filter(|w| !STOP.contains(&w.as_str()) && !VERBS.contains(&w.as_str())).collect();
    // "Find" alone can only mean something called that.
    if telling.is_empty() { said.iter().any(|w| have.contains(w)) } else { telling.iter().any(|w| have.iter().any(|h| h == *w || w.len() > 3 && ratio(w, h) >= 0.8)) }
}

/// A different name for each control, safe to put in quotation marks.
pub fn option_names(options: &[&Element]) -> Vec<String> {
    names_up_to(options, 60)
}

/// The same with names of up to `most` letters.
pub fn names_up_to(options: &[&Element], most: usize) -> Vec<String> {
    let full = |o: &Element| if o.name.trim().is_empty() || most <= 60 { label(o) } else { o.name.clone() };
    let plain: Vec<String> = options.iter().map(|o| Some(tame(&full(o), most)).filter(|n| !n.is_empty()).unwrap_or_else(|| role_name(o.role).into())).collect();
    let mut out: Vec<String> = Vec::with_capacity(plain.len());
    for (n, o) in plain.iter().zip(options) {
        let twice = plain.iter().filter(|p| *p == n).count() > 1 || n.eq_ignore_ascii_case(NONE);
        let name = if twice { format!("{n} ({})", role_name(o.role)) } else { n.clone() };
        let (mut unique, mut k) = (name.clone(), 2);
        while out.contains(&unique) {
            unique = format!("{name} {k}");
            k += 1;
        }
        out.push(unique);
    }
    out
}

/// The form the `models` crate knows best: the kind of control, then its name in quotes. It makes repeated names differ.
pub fn options_for_model(options: &[&Element]) -> Vec<String> {
    options.iter().map(|o| format!("{} \"{}\"", role_name(o.role).replace(' ', "_"), tame(&label(o), 60))).collect()
}

/// Asks the model, twice when its confidence is only something it says. A measured confidence has already been checked
/// with the list the other way round by the `models` crate. An answer that depends on the order is a guess.
pub fn ask_model(model: &dyn Model, request: &str, title: &str, names: &[String]) -> Result<(Option<usize>, f32), ModelError> {
    let valid = |c: deepdive_types::Choice| match c.index {
        Some(i) if i >= names.len() => Err(ModelError::Failed("the model gave an unusable answer".into())),
        _ => Ok((c.index, if c.confidence.is_finite() { c.confidence.clamp(0.0, 1.0) } else { 0.0 }, c.measured)),
    };
    let (one, p1, measured) = valid(model.choose(request, title, names)?)?;
    if measured {
        return Ok((one, p1));
    }
    let backwards: Vec<String> = names.iter().rev().cloned().collect();
    let (two, p2, _) = valid(model.choose(request, title, &backwards)?)?;
    let two = two.map(|i| names.len() - 1 - i);
    Ok(if one == two {
        (one, (p1 + p2) / 2.0)
    } else if p1 >= p2 {
        (one, p1 / 2.0)
    } else {
        (two, p2 / 2.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{el, Brainy};
    use crate::steps::parse;

    fn screen() -> Vec<Element> {
        let rows = [
            (Role::Button, "Save"), (Role::Button, "Save As"), (Role::Checkbox, "Dark theme"), (Role::Field, "Title"), (Role::Field, "Search"),
            (Role::Button, "Italic"), (Role::MenuItem, "View"),
        ];
        rows.iter().enumerate().map(|(i, (r, n))| el(i as u32 + 1, *r, n)).collect()
    }
    fn words_pick(raw: &str, els: &[Element]) -> Pick {
        let s = parse(raw);
        by_words(&s, &candidates(&s, els))
    }
    fn name(p: Pick) -> String {
        match p {
            Pick::One { element, .. } => format!("{} {}", role_name(element.role), element.name),
            Pick::Several(v) => format!("{} fit", v.len()),
            Pick::Nothing => "nothing".into(),
        }
    }

    #[test]
    fn words_settle_it_without_a_model() {
        for (raw, want) in [
            ("click Save", "button Save"), ("click the save as button", "button Save As"), ("type hi in Title", "field Title"), ("search for cats", "field Search"),
            ("click Italic", "button Italic"), ("open the View menu", "menu item View"), ("check the Dark theme", "checkbox Dark theme"), ("click \"Save\" button", "button Save"),
            ("make the background black", "nothing"), ("type hello", "nothing"), ("click", "nothing"),
        ] {
            assert_eq!(name(words_pick(raw, &screen())), want, "{raw}");
        }
        let mut s = screen();
        s[3].focused = true;
        assert_eq!(name(words_pick("type hello", &s)), "field Title");
        assert_eq!(name(words_pick("type hello", &s[3..4])), "field Title");
    }

    #[test]
    fn equally_exact_is_never_guessed() {
        let mut two = vec![el(1, Role::Button, "Save"), el(2, Role::MenuItem, "Save")];
        assert_eq!(name(words_pick("click Save", &two)), "2 fit");
        assert_eq!(name(words_pick("click Save button", &two)), "button Save");
        two[1].enabled = false;
        assert_eq!(name(words_pick("click Save", &two)), "button Save");
        // The words beside a button are not a second button, and one row listed twice is one row.
        assert_eq!(name(words_pick("click Save", &[el(1, Role::Button, "Save"), el(2, Role::Text, "Save")])), "button Save");
        let mut row = vec![el(1, Role::ListItem, "Inbox"), el(2, Role::ListItem, "Inbox")];
        assert_eq!(name(words_pick("click Inbox", &row)), "2 fit");
        row[1].rect = row[0].rect;
        assert_eq!(name(words_pick("click Inbox", &row)), "item Inbox");
    }

    #[test]
    fn every_option_gets_its_own_name() {
        let rows = [(Role::Button, "Save"), (Role::MenuItem, "Save"), (Role::ListItem, "say \"hi\"\n"), (Role::ListItem, "none of these"), (Role::ListItem, "x"), (Role::ListItem, "x"), (Role::Field, "")];
        let rows: Vec<Element> = rows.iter().enumerate().map(|(i, (r, n))| el(i as u32, *r, n)).collect();
        let names = option_names(&rows.iter().collect::<Vec<_>>());
        assert_eq!(names.iter().collect::<HashSet<_>>().len(), names.len());
        assert!(!names.iter().any(|n| n == NONE || n.contains(['"', '\n'])), "{names:?}");
    }

    #[test]
    fn shortlist_keeps_the_right_one() {
        let mut many: Vec<Element> = (0..300).map(|i| el(i, Role::ListItem, &format!("Row {i}"))).collect();
        many.push(el(300, Role::Button, "Export to PDF"));
        let pool: Vec<&Element> = many.iter().collect();
        let (top, _) = shortlist("export this as a pdf", &pool, MAX_OPTIONS);
        assert_eq!((top[0].name.as_str(), top.len()), ("Export to PDF", 20));
        assert!(option_names(&top).join(", ").len() < 1500);
    }

    #[test]
    fn greyed_out_controls_do_not_crowd_out_the_rest() {
        let mut all = vec![el(0, Role::Button, "Memory recall"), el(1, Role::Button, "Memory add")];
        all[0].enabled = false;
        let pool: Vec<&Element> = all.iter().collect();
        let (top, _) = shortlist("recall the memory", &pool, MAX_OPTIONS);
        assert_eq!(top.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Memory add"]);
        assert_eq!(shortlist("recall the memory", &pool[..1], MAX_OPTIONS).0.len(), 1);
    }

    #[test]
    fn asked_both_ways_round() {
        let names: Vec<String> = ["Save", "Dark theme", "Search"].map(String::from).to_vec();
        let ask = |m: &Brainy| ask_model(m, "make the background black", "App", &names).unwrap();
        let steady = Brainy::picks("Dark theme", 0.9, false);
        let (i, p) = ask(&steady);
        assert!(i == Some(1) && (p - 0.9).abs() < 1e-6);
        assert_eq!(steady.asked(), 2);
        // It always takes the first on the list, so it is guessing.
        let (_, p) = ask(&Brainy::picks("", 0.9, false));
        assert!(p < 0.5);
        // Its own probabilities were already checked both ways round by the models crate.
        let measured = Brainy::picks("Dark theme", 0.9, true);
        assert_eq!((ask(&measured), measured.asked()), ((Some(1), 0.9), 1));
        assert_eq!(ask(&Brainy::picks("zebra", 0.9, false)).0, None);
    }
}
