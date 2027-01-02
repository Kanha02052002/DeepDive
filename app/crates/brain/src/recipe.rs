//! Skill folders: know-how for the planning model, one `SKILL.md` per kind of job. A skill can advise and it can narrow what
//! the model may do, never widen it: every step still goes through the same safety rules, and nothing in here is ever run.

use crate::words::words;
use std::collections::BTreeMap;
use std::path::Path;

const MOST_FILE: u64 = 16 * 1024;
/// Longer ones are refused, never cut: the part that is cut could be the warning.
const MOST_BODY: usize = 4000;
const MOST_SKILLS: usize = 50;
/// What a skill may use that does not say what it needs: only looking.
const LOOKS: &[&str] = &["find", "look_in", "check"];
/// Every skill may end the job, ask the person, or make way for another skill.
const ENDS: &[&str] = &["ask", "done", "cannot", "skill"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recipe {
    pub name: String,
    pub title: String,
    pub description: String,
    /// Groups of words that call it: every word of one group has to be in the request.
    pub words: Vec<Vec<String>>,
    pub actions: Vec<String>,
    /// Another skill that fits goes first: most jobs begin with finding something.
    pub yields: bool,
    pub body: String,
}

impl Recipe {
    pub fn allows(&self, action: &str) -> bool {
        // A picture shows no more than the names and texts that a skill with a window gets anyway.
        // The same two things in a window where only a picture tells what is there.
        let action = match action {
            "point" => "press",
            "write" => "type",
            other => other,
        };
        ENDS.contains(&action) || self.actions.iter().any(|a| a == action) || action == "look" && crate::plan::needs_window(self)
    }
}

/// Reads one `SKILL.md`. `folder` is the name of the folder it is in.
pub fn parse(text: &str, folder: &str) -> Result<Recipe, String> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let rest = text.strip_prefix("---\n").ok_or("it does not begin with a line of three dashes")?;
    let (head, body) = rest.split_once("\n---\n").or_else(|| rest.strip_suffix("\n---").map(|h| (h, ""))).ok_or("the settings on top have no closing line of three dashes")?;
    let set = settings(head)?;
    let need = |k: &str| set.get(k).map(|v| v.trim()).filter(|v| !v.is_empty()).ok_or(format!("\"{k}\" is missing"));
    let name = need("name")?;
    let plain = name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !plain || name.len() > 64 || name.starts_with('-') || name.ends_with('-') || name.contains("--") {
        return Err("the name may only have small letters, digits and single hyphens, 64 at most".into());
    }
    if name != folder {
        return Err(format!("the name \"{name}\" differs from its folder \"{folder}\""));
    }
    let description = need("description")?;
    if description.chars().count() > 1024 {
        return Err("the description is longer than 1,024 characters".into());
    }
    let body = body.trim();
    match body.chars().count() {
        0 => return Err("there are no instructions in it".into()),
        n if n > MOST_BODY => return Err(format!("the instructions have {n} characters, and {MOST_BODY} is the most")),
        _ => {}
    }
    let extra = |k: &str| set.get(&format!("metadata.deepdive-{k}")).map(|v| v.trim()).filter(|v| !v.is_empty());
    let actions: Vec<String> = match extra("actions") {
        Some(a) => a.split([' ', ',']).filter(|a| !a.is_empty()).map(Into::into).collect(),
        None => LOOKS.iter().map(|a| a.to_string()).collect(),
    };
    if let Some(a) = actions.iter().find(|a| !crate::plan::known(a)) {
        return Err(format!("there is no action called \"{a}\""));
    }
    let groups = extra("words").unwrap_or("").split(',').map(|g| words(g).iter().map(|w| stem(w)).collect::<Vec<_>>()).filter(|g| !g.is_empty()).collect();
    Ok(Recipe {
        name: name.into(),
        title: extra("title").map_or_else(|| name.replace('-', " "), Into::into),
        description: description.into(),
        words: groups,
        actions,
        yields: extra("yields") == Some("true"),
        body: body.into(),
    })
}

/// The part of YAML that skills use: `key: value`, quotes, texts over several lines with `>` or `|`, and one level under `metadata`.
fn settings(head: &str) -> Result<BTreeMap<String, String>, String> {
    let lines: Vec<&str> = head.lines().collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let (mut out, mut under, mut i) = (BTreeMap::new(), None::<String>, 0);
    while i < lines.len() {
        let (l, n) = (lines[i], i + 2);
        i += 1;
        if l.trim().is_empty() || l.trim_start().starts_with('#') {
            continue;
        }
        let deep = indent(l);
        let (key, value) = l.trim().split_once(':').filter(|(k, v)| !k.contains([' ', '"', '\'', '[', '{']) && (v.is_empty() || v.starts_with(' '))).ok_or(format!("line {n} is not \"key: value\""))?;
        let value = value.trim();
        let full = match (deep, &under) {
            (0, _) => {
                under = None;
                key.to_string()
            }
            (_, Some(u)) => format!("{u}.{key}"),
            _ => return Err(format!("line {n} is further in than it should be")),
        };
        let text = match value.chars().next() {
            None if deep == 0 => {
                under = Some(key.into());
                continue;
            }
            None => return Err(format!("line {n} has nothing after the colon")),
            Some(style @ ('>' | '|')) => {
                let mut part = vec![];
                while i < lines.len() && (lines[i].trim().is_empty() || indent(lines[i]) > deep) {
                    part.push(lines[i].trim());
                    i += 1;
                }
                part.join(if style == '>' { " " } else { "\n" })
            }
            Some(q @ ('"' | '\'')) => value[1..].strip_suffix(q).filter(|v| !v.contains(q)).ok_or(format!("the quotes in line {n} do not match"))?.to_string(),
            Some('[' | '{' | '&' | '*' | '!') => return Err(format!("line {n} uses a list or another form that is not supported")),
            Some(_) => value.split(" #").next().unwrap_or("").trim().to_string(),
        };
        if out.insert(full, text).is_some() {
            return Err(format!("\"{key}\" is there twice, in line {n}"));
        }
    }
    Ok(out)
}

/// All skills directly in `folder`, by name, and why the others cannot be used. Links are not followed and scripts are not looked at.
pub fn load(folder: &Path) -> (Vec<Recipe>, Vec<(String, String)>) {
    let (mut good, mut bad) = (vec![], vec![]);
    let Ok(all) = std::fs::read_dir(folder) else { return (good, bad) };
    let mut all: Vec<_> = all.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).collect();
    all.sort_by_key(|e| e.file_name());
    for e in all.into_iter().take(MOST_SKILLS) {
        let name = e.file_name().to_string_lossy().into_owned();
        let file = e.path().join("SKILL.md");
        let one = match std::fs::symlink_metadata(&file) {
            Err(_) => Err("there is no SKILL.md in it".to_string()),
            Ok(m) if !m.is_file() => Err("its SKILL.md is a link or a folder".into()),
            Ok(m) if m.len() > MOST_FILE => Err("its SKILL.md is larger than 16 KB".into()),
            Ok(_) => std::fs::read_to_string(&file).map_err(|_| "its SKILL.md could not be read as text".to_string()).and_then(|t| parse(&t, &name)),
        };
        match one {
            Ok(r) => good.push(r),
            Err(why) => bad.push((name, why)),
        }
    }
    (good, bad)
}

/// "files" and "file" are the same word here.
fn stem(w: &str) -> String {
    w.strip_suffix('s').filter(|r| r.len() >= 3 && !r.ends_with(['s', 'i', 'u'])).unwrap_or(w).into()
}

/// The words of a request that say what kind of job it is. Words in quotes are what to type or look for.
fn telling(request: &str) -> Vec<String> {
    let bare: String = request.split('"').step_by(2).collect::<Vec<_>>().join(" ");
    words(&bare).iter().map(|w| stem(w)).collect()
}

/// "Use the skill X": the person has chosen, and nobody else does.
pub fn named<'a>(request: &str, all: &'a [Recipe]) -> Option<&'a Recipe> {
    let said = telling(request);
    let calls = |r: &&Recipe| [&r.name, &r.title].iter().any(|n| crate::words::has_run(&said, &words(n).iter().map(|w| stem(w)).collect::<Vec<_>>()));
    all.iter().find(calls).filter(|_| said.iter().any(|w| w == "skill"))
}

/// The skill for a request, by plain word rules: the same answer every time, at no cost. None when nothing fits or two fit equally.
/// For a strong model it is only a hint; a weak one gets the skill at once.
pub fn pick<'a>(request: &str, all: &'a [Recipe]) -> Option<&'a Recipe> {
    if let Some(r) = named(request, all) {
        return Some(r);
    }
    let said = telling(request);
    let there = |w: &String| said.iter().any(|s| s == w || w.len() >= 6 && s.len().abs_diff(w.len()) <= 1 && deepdive_types::near(w, s).is_some());
    let fits = |r: &Recipe| r.words.iter().filter(|g| g.iter().all(there)).map(Vec::len).max();
    let mut hits: Vec<(usize, &Recipe)> = all.iter().filter_map(|r| Some((fits(r)?, r))).collect();
    if hits.iter().any(|h| !h.1.yields) {
        hits.retain(|h| !h.1.yields);
    }
    let best = hits.iter().map(|h| h.0).max()?;
    let mut top = hits.iter().filter(|h| h.0 == best);
    let one = top.next()?;
    top.next().is_none().then_some(one.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "---\nname: a-b\ndescription: Does it.\n";
    fn shipped() -> Vec<Recipe> {
        let (good, bad) = load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../skills"));
        assert!(bad.is_empty() && good.len() >= 2, "{bad:?}");
        good
    }

    #[test]
    fn reads_what_skills_use_and_says_what_is_wrong() {
        let r = parse(&format!("\u{feff}{HEAD}license: MIT # ours\nmetadata:\n  deepdive-title: >\n    A and\n    B\n  deepdive-words: \"find files, 'x'\"\n  deepdive-actions: 'find ask'\nallowed-tools: open\n---\nDo it.\n").replace('\n', "\r\n"), "a-b").unwrap();
        assert_eq!((r.title.as_str(), r.body.as_str(), r.yields), ("A and B", "Do it.", false));
        assert_eq!(r.words, [vec!["find".to_string(), "file".into()], vec!["x".into()]]);
        assert!(r.allows("find") && r.allows("done") && !r.allows("open") && !r.allows("look_in"));
        // Without a list it may only look.
        let r = parse(&format!("{HEAD}---\nDo it."), "a-b").unwrap();
        assert!(r.allows("look_in") && r.allows("ask") && !r.allows("file") && !r.allows("press") && !r.allows("open"));
        let body = |n: usize| format!("{HEAD}---\n{}", "x".repeat(n));
        assert!(parse(&body(MOST_BODY), "a-b").is_ok());
        for (text, folder, why) in [
            (body(MOST_BODY + 1), "a-b", "is the most"),
            (body(0), "a-b", "no instructions"),
            (format!("{HEAD}---\nDo it."), "other", "differs from its folder"),
            (format!("{HEAD}Do it."), "a-b", "no closing line"),
            ("Do it.".into(), "a-b", "does not begin"),
            ("---\nname: A b\ndescription: x\n---\ny".into(), "A b", "small letters"),
            ("---\nname: a--b\ndescription: x\n---\ny".into(), "a--b", "small letters"),
            ("---\nname: a-b\n---\ny".into(), "a-b", "\"description\" is missing"),
            (format!("---\nname: a-b\ndescription: {}\n---\ny", "x".repeat(1025)), "a-b", "1,024"),
            (format!("{HEAD}metadata:\n  deepdive-actions: run\n---\ny"), "a-b", "no action called \"run\""),
            (format!("{HEAD}license: [a]\n---\ny"), "a-b", "line 4"),
            (format!("{HEAD}  deeper: a\n---\ny"), "a-b", "line 4 is further in"),
            (format!("{HEAD}license: \"a\n---\ny"), "a-b", "quotes in line 4"),
            (format!("{HEAD}name: a-b\n---\ny"), "a-b", "there twice"),
        ] {
            let e = parse(&text, folder).unwrap_err();
            assert!(e.contains(why), "{e}, not {why}");
        }
    }

    #[test]
    fn shipped_skills_are_short_and_show_only_what_exists() {
        for r in shipped() {
            assert!(r.body.chars().count() <= 2000, "{} has {}", r.name, r.body.chars().count());
            assert!(!r.words.is_empty() && !r.description.is_empty(), "{}", r.name);
            let mut shown = 0;
            for (at, _) in r.body.match_indices("{\"do\"") {
                let line = r.body[at..].lines().next().unwrap();
                let v = crate::plan::object(line).unwrap_or_else(|| panic!("{}: {line}", r.name));
                assert!(r.allows(v["do"].as_str().unwrap()), "{}: {line}", r.name);
                assert!(crate::plan::read(&v.to_string(), &[], &[]).is_ok(), "{}: {line}", r.name);
                shown += 1;
            }
            assert!(shown >= 3, "{}", r.name);
        }
    }

    #[test]
    fn a_skill_is_chosen_by_its_words() {
        let all = shipped();
        let file = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/skills.jsonl")).unwrap();
        let (mut right, mut wrong) = ([0, 0], vec![]);
        for l in file.lines().filter(|l| !l.trim().is_empty()) {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            let got = pick(v["request"].as_str().unwrap(), &all).map_or("", |r| r.name.as_str());
            if got == v["skill"].as_str().unwrap() {
                right[v["aside"].as_bool().unwrap() as usize] += 1;
            } else {
                wrong.push(format!("{v}: {got:?}"));
            }
        }
        println!("right {} and {} of those kept aside\n{}", right[0], right[1], wrong.join("\n"));
        // A miss does little harm, because the general rules go on. A wrong skill does.
        let bad = wrong.iter().filter(|w| !w.ends_with("\"\"")).count();
        assert!(bad == 0 && wrong.len() * 10 <= right[0] + right[1], "{}", wrong.join("\n"));
    }

    #[test]
    fn a_tie_or_a_quote_picks_none() {
        let one = |name: &str, words: &str, yields: bool| parse(&format!("---\nname: {name}\ndescription: x\nmetadata:\n  deepdive-words: {words}\n  deepdive-yields: \"{yields}\"\n---\ny"), name).unwrap();
        let all = [one("a", "find file", true), one("b", "compare file", false), one("c", "sort file", false)];
        let name = |s: &str| pick(s, &all).map(|r| r.name.clone());
        assert_eq!(name("find a file"), Some("a".into()));
        assert_eq!(name("find and compare two files"), Some("b".into()));
        assert_eq!(name("compare and sort files"), None);
        assert_eq!(name("write \"find the file\" here"), None);
        assert_eq!(name("use the skill c on this"), Some("c".into()));
    }
}
