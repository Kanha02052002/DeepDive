//! A web page as the planning model gets it: only the page, without the bars of the browser, in the order it is read, and with
//! enough of it to answer from. Everything stays data: names and texts are tamed and handed over as JSON.

use crate::choose::{candidates, label, names_up_to, shortlist};
use crate::safety::BROWSERS;
use crate::steps::{Kind, Step};
use crate::words::tame;
use deepdive_types::{Element, Role, Snapshot};
use std::collections::HashSet;

const MOST_CONTROLS: usize = 120;
/// So many places are kept for links, which are what leads on. The rest is for search boxes and buttons.
const MOST_LINKS: usize = 95;
/// Letters of text, all together.
const MOST_TEXT: usize = 7000;
const LONGEST: usize = 500;
/// A result of a search has a long name, and what tells it apart is often at the end.
const NAME: usize = 110;

pub fn is_browser(app: &str) -> bool {
    BROWSERS.contains(&app.to_lowercase().as_str())
}

pub fn is(snap: &Snapshot) -> bool {
    is_browser(&snap.window.app) && snap.elements.iter().any(|e| e.web)
}

/// The controls of the page that a plan may use. When there are too many, those stay that have most to do with the request, and
/// links before others. They are listed from the top down, so that "the second result" can be counted.
pub fn choices<'a>(request: &str, snap: &'a Snapshot) -> (Vec<&'a Element>, Vec<String>) {
    let all: Vec<&Element> = candidates(&Step::new(Kind::Press, ""), &snap.elements).into_iter().filter(|e| e.web && !e.password).collect();
    let (best, _) = shortlist(request, &all, all.len());
    let (links, others): (Vec<&Element>, Vec<&Element>) = best.into_iter().partition(|e| e.role == Role::Link);
    let room = MOST_CONTROLS - links.len().min(MOST_LINKS);
    let others: Vec<&Element> = others.into_iter().take(room).collect();
    let mut top: Vec<&Element> = links.into_iter().take(MOST_CONTROLS - others.len()).chain(others).collect();
    top.sort_by_key(|e| e.id);
    let names = names_up_to(&top, NAME);
    (top, names)
}

/// What stands just before each control that shares its name with another, such as the product above a "Buy" link.
pub fn beside(snap: &Snapshot, els: &[&Element]) -> Vec<String> {
    let twice = |e: &Element| els.iter().filter(|o| label(o) == label(e)).count() > 1;
    els.iter()
        .map(|e| {
            if !twice(e) {
                return String::new();
            }
            let at = snap.elements.iter().position(|o| o.id == e.id).unwrap_or(0);
            // Not beyond the last one of the same name: what stands there belongs to that one.
            let words = |list: &mut dyn Iterator<Item = &Element>| -> Vec<String> {
                list.take_while(|o| label(o) != label(e)).filter(|o| o.web && matches!(o.role, Role::Text | Role::Link)).map(|o| tame(&o.name, 50)).filter(|t| !t.is_empty()).take(3).collect()
            };
            let mut near = words(&mut snap.elements[..at].iter().rev());
            near.reverse();
            if near.is_empty() {
                near = words(&mut snap.elements[at + 1..].iter());
            }
            tame(&near.join(" "), 90)
        })
        .collect()
}

/// What the page says, from the top down, and whether some of it had to be left out.
pub fn texts(snap: &Snapshot, names: &[String]) -> (Vec<String>, bool) {
    // A link's own words are in the list of controls already.
    let named: HashSet<&str> = names.iter().map(String::as_str).collect();
    let (mut out, mut left): (Vec<String>, usize) = (vec![], MOST_TEXT);
    for e in snap.elements.iter().filter(|e| e.web && e.role == Role::Text) {
        let text = tame(&e.name, LONGEST);
        if text.is_empty() || named.contains(tame(&e.name, NAME).as_str()) || out.last() == Some(&text) {
            continue;
        }
        let long = text.chars().count();
        if long > left {
            return (out, true);
        }
        left -= long;
        out.push(text);
    }
    (out, false)
}

/// Almost nothing can be read here, so only a picture can tell what it is.
pub fn bare(snap: &Snapshot) -> bool {
    let page = is(snap);
    let here = |e: &&Element| !page && !is_browser(&snap.window.app) || e.web;
    let letters: usize = snap.elements.iter().filter(here).filter(|e| e.role == Role::Text).map(|e| e.name.chars().count()).sum();
    let controls = snap.elements.iter().filter(here).filter(|e| !matches!(e.role, Role::Text | Role::Other | Role::Document) && !label(e).is_empty()).count();
    letters < 40 && controls < 3
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{el, window};

    fn page(els: Vec<(Role, &str, bool)>) -> Snapshot {
        let elements = els.into_iter().enumerate().map(|(i, (role, name, web))| Element { web, ..el(i as u32, role, name) }).collect();
        Snapshot { window: window(1, "Shop", "chrome"), elements, took_ms: 1, fingerprint: 0 }
    }

    #[test]
    fn only_the_page_and_in_order() {
        let s = page(vec![(Role::Field, "Address and search bar", false), (Role::Button, "Reload", false), (Role::Text, "Shoes for all", true), (Role::Link, "Red shoes", true), (Role::Text, "Red shoes", true), (Role::Button, "Filter", true)]);
        assert!(is(&s) && !bare(&page(vec![(Role::Text, &"x".repeat(50), true)])));
        let (els, names) = choices("filter", &s);
        assert_eq!(names, ["Red shoes", "Filter"]);
        assert_eq!(els.len(), 2);
        assert_eq!(texts(&s, &names), (vec!["Shoes for all".to_string()], false));
    }

    #[test]
    fn twins_are_told_apart_by_what_is_next_to_them() {
        let s = page(vec![(Role::Text, "Red shoes", true), (Role::Text, "\u{20b9}999", true), (Role::Link, "Details", true), (Role::Text, "Blue shoes", true), (Role::Text, "\u{20b9}799", true), (Role::Link, "Details", true), (Role::Link, "Help", true)]);
        let (els, names) = choices("the blue ones", &s);
        assert_eq!(names, ["Details (link)", "Details (link) 2", "Help"]);
        assert_eq!(beside(&s, &els), ["Red shoes \u{20b9}999", "Blue shoes \u{20b9}799", ""]);
    }

    #[test]
    fn a_huge_page_stays_within_its_limits() {
        let long = "word ".repeat(90);
        let mut all: Vec<(Role, &str, bool)> = vec![];
        let names: Vec<String> = (0..300).map(|i| format!("Story number {i}")).collect();
        for n in &names {
            all.push((Role::Link, n, true));
            all.push((Role::Text, &long, true));
            all.push((Role::Text, "between", true));
        }
        all.push((Role::Field, "Search the site", true));
        let s = page(all);
        let (els, names) = choices("open story number 299", &s);
        assert!(els.len() == MOST_CONTROLS && names.contains(&"Story number 299".to_string()) && names.contains(&"Search the site".to_string()));
        let (texts, cut) = texts(&s, &names);
        assert!(cut && texts.iter().map(|t| t.len()).sum::<usize>() <= MOST_TEXT);
        assert!(els.windows(2).all(|w| w[0].id < w[1].id));
    }

    #[test]
    fn a_page_without_words_is_bare() {
        assert!(bare(&page(vec![(Role::Field, "Address and search bar", false), (Role::Button, "Reload", false), (Role::Button, "Back", false), (Role::Document, "poster.png", true)])));
        assert!(!bare(&page(vec![(Role::Link, "One", true), (Role::Link, "Two", true), (Role::Link, "Three", true)])));
    }
}
