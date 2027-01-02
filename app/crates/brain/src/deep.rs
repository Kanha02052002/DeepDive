//! Whole tasks: the planning model says one step, it is checked and done, what came of it goes back, and so on until the model has
//! something to tell the person. What a weaker model gets wrong is caught here where plain code can see it, and said back to it.
//!
//! It is part of `run`, so that every step goes through the same checks and questions as one the person typed.

use super::*;
use crate::guide::{self, Spent};
use crate::plan::{Around, Next, Turn};
use crate::recipe::{self, Recipe};
use crate::route::Facts;
use std::collections::{HashMap, HashSet};

/// How often one answer may be tried, and how many steps in a row may come to nothing.
const TRIES: u32 = 3;
const MISSES: u32 = 3;
/// How long a quick decision may take, and how sure it has to be. Without it the planning model decides, as it does otherwise.
const QUICK: Duration = Duration::from_secs(4);
const SURE_OF_SKILL: f32 = 0.6;
/// What a model can work around. A "no" of the person or of the safety rules, and a step of which nobody knows whether it worked,
/// end the job instead.
const WORKABLE: &[&str] = &["not_found", "not_ready", "no_effect", "failed", "blocked", "closed", "no_window", "screen"];

impl Run<'_> {
    pub(super) fn plan(&mut self, goal: &str) -> bool {
        match self.plan_steps(goal) {
            Ok(ok) => ok,
            Err(f) => self.report(f),
        }
    }

    /// A request that rules would only take a part of. `None` when they may have it.
    pub(super) fn as_a_whole(&mut self, text: &str) -> Option<bool> {
        if self.known(text) || steps::split(text).iter().any(|p| self.known(p)) {
            return None;
        }
        // "Open the second result" after looking for files means one of those.
        if steps::parse(text).kind == Kind::File && !self.page_was_told() && lock(&self.sh.talk).looked.is_some_and(|l| l.elapsed() < FRESH) {
            return None;
        }
        let planner = self.planner();
        if self.person() && planner.is_ok() && (route::whole(text) || self.page_was_told() && route::points(text)) {
            return Some(self.plan(text));
        }
        if planner.is_ok() && self.person() {
            return None;
        }
        // Without a model for the rest, the program is still opened, and what is left is said.
        if let Some((first, rest)) = route::errand(text) {
            if self.steps(steps::split(first)) && !self.job.stopped() {
                self.problem(format!("I only did \"{}\", not \"{}\". {}", tame(first, 80), tame(rest, 120), planner.err().unwrap_or_else(|| "Another program cannot ask for the rest in one go.".into())));
            }
            return Some(false);
        }
        // Without a model for the rest, a search is still only for what was to be searched for.
        let (first, rest) = route::second(text).filter(|(first, _)| route::looks_up(first))?;
        let search = web::join(steps::split(first));
        if !route::needs_model(rest) {
            return Some(self.steps(search.into_iter().chain(steps::split(rest)).collect()));
        }
        if self.steps(search) && !self.job.stopped() {
            self.problem(format!("I only did the search, not \"{}\". {}", tame(rest, 120), planner.err().unwrap_or_else(|| "Another program cannot ask for the rest in one go.".into())));
        }
        Some(false)
    }

    // ---- what was said before ------------------------------------------------------------------------------------

    /// The last few requests and answers. Those that tell what was on the screen only when that may be sent.
    pub(super) fn said_before(&self, all: bool) -> Vec<(String, String)> {
        lock(&self.sh.talk).said.iter().filter(|s| s.at.elapsed() < FRESH && (all || !s.seen)).map(|s| (s.person.clone(), s.answer.clone())).collect()
    }

    pub(super) fn remember(&self, person: &str, answer: &str, seen: bool) {
        let mut t = lock(&self.sh.talk);
        t.said.push_back(Said { at: Instant::now(), person: person.into(), answer: tame(answer, 1500), seen });
        if t.said.len() > 4 {
            t.said.pop_front();
        }
    }

    /// Was the last thing DeepDive did to tell about a page or a window? Then "the second one" is on it.
    fn page_was_told(&self) -> bool {
        let t = lock(&self.sh.talk);
        t.said.back().is_some_and(|s| s.seen && s.at.elapsed() < FRESH && t.looked.is_none_or(|l| l < s.at) && t.last.as_ref().is_none_or(|l| l.at < s.at))
    }

    /// The person's own words, now and just before.
    fn own(&self) -> Vec<String> {
        let mut own = words(&self.said);
        own.extend(lock(&self.sh.talk).said.iter().filter(|s| s.at.elapsed() < FRESH).flat_map(|s| words(&s.person)));
        own
    }

    /// Does this planned step follow from the person's own words?
    pub(super) fn follows(&self, step: &Step, el: Option<&Element>) -> bool {
        if !step.planned || !self.person() || el.is_some() && !page::is_browser(&self.app()) {
            return false;
        }
        route::follows(&self.own(), step, el)
    }

    // ---- looking -------------------------------------------------------------------------------------------------

    /// The window in use, if there is one that may be read. A blocked one is as good as none: it is not even looked at.
    fn view(&mut self) -> Result<Option<Snapshot>, Fault> {
        if self.window.is_none() || safety::blocked(&self.app(), &self.rules()).is_some() {
            return Ok(None);
        }
        // One that gave no answer is only asked again, not waited for.
        let silent = self.unread.is_some() && self.window.as_ref().map(|w| w.id) == self.unread;
        match if silent { self.snapshot() } else { self.glance() } {
            Err(Fault::Fail("closed", _)) => {
                self.window = None;
                Ok(None)
            }
            other => other.map(Some),
        }
    }

    /// Waits until a page has come and holds still, so that the next look is not at the old one or at half of the new one.
    /// False when nothing has changed since `before`.
    fn page_settles(&mut self, before: Option<&Snapshot>) -> Result<bool, Fault> {
        let l = self.sh.limits;
        let (began, mut last) = (Instant::now(), None);
        loop {
            let Some(s) = self.view()? else { return Ok(true) };
            let moved = before.is_none_or(|b| (b.window.id, &b.window.title, b.fingerprint) != (s.window.id, &s.window.title, s.fingerprint));
            // A browser may show its own bars long before the page.
            let there = !page::is_browser(&s.window.app) || page::is(&s) || began.elapsed() > l.first;
            if moved && there && last == Some(s.fingerprint) || began.elapsed() > if moved { l.later / 2 } else { l.first } {
                return Ok(moved);
            }
            last = Some(s.fingerprint);
            self.sh.nap(&self.job, l.twice * 8);
            if self.job.stopped() {
                return Err(Fault::Stopped);
            }
        }
    }

    /// A picture of the window in use, for a model that may see the screen. Never of one with a place for a password.
    pub(super) fn picture(&mut self, m: &dyn Model) -> Result<String, String> {
        self.allowed(m)?;
        let said = |f: Fault| if let Fault::Fail(_, why) = f { why } else { "the window changed".into() };
        let id = self.may_read().map_err(said)?;
        if self.unread == Some(id) {
            return self.picture_of_silent(id);
        }
        let snap = self.snapshot().map_err(said)?;
        if snap.elements.iter().any(|e| e.password || (e.focused || e.filled) && safety::secret(e)) {
            return Err("the window has a place for a password or a card, so no picture is taken".into());
        }
        trace::log("look", format!("a picture of {}", snap.window.app));
        self.w.screen.picture(id).map_err(|e| e.to_string())
    }

    /// The same for a window whose controls gave no answer. When it cannot even be told whether a password is on show, the person
    /// decides, once.
    fn picture_of_silent(&mut self, id: WindowId) -> Result<String, String> {
        let app = tame(&self.app(), 40);
        trace::log("look", format!("a picture of {app}, which gives no answer"));
        let yes = self.unchecked == Some(id);
        match if yes { self.w.screen.picture_unchecked(id) } else { self.w.screen.picture(id) } {
            Err(ScreenError::Refused(why)) if why == UNCHECKED && !yes => {
                let ask = self.ask(format!("Show the model a picture of {app}?"), format!("{app} does not tell what is in its window, so I can only go by a picture, and {UNCHECKED}. Everything you see in that window is in the picture"));
                match ask {
                    Ok(true) => {
                        self.unchecked = Some(id);
                        self.w.screen.picture_unchecked(id).map_err(|e| e.to_string())
                    }
                    _ => Err("you did not want a picture of it to be shown to the model".into()),
                }
            }
            other => other.map_err(|e| e.to_string()),
        }
    }

    // ---- the loop ------------------------------------------------------------------------------------------------

    /// What a plan may use besides the window it is in.
    fn around(&mut self) -> Around {
        let rules = self.rules();
        let mut windows: Vec<String> = self.w.screen.windows().into_iter().filter(|w| safety::blocked(&w.app, &rules).is_none()).map(|w| as_shown(&w)).collect();
        windows.truncate(25);
        let mut apps: Vec<String> = self.w.screen.apps().into_iter().filter(|a| !safety::risky_name(a)).map(|a| tame(&a, 40)).collect();
        apps.truncate(160);
        Around { windows, apps, found: vec![] }
    }

    /// What the model for quick decisions says, when the person has chosen one and it is sure enough. Only the request goes there.
    fn which_skill<'a>(&self, goal: &str, skills: &'a [Recipe]) -> Option<&'a Recipe> {
        let m = self.sh.parts.choose.clone();
        self.allowed(&*m).ok()?;
        let options: Vec<String> = skills.iter().map(|r| format!("{}: {}", r.title, r.description)).collect();
        let about = tame(goal, 600);
        let c = self.sh.aside_for(&self.job, QUICK, move || m.weigh("Which of these ways of working fits what the user asks for?", &about, &options))?.ok()?.ok()?;
        c.index.filter(|_| c.confidence >= SURE_OF_SKILL).and_then(|i| skills.get(i))
    }

    /// The mail the person wants, as a step that opens it filled in. `None` when the model has no usable words for it.
    fn write_mail(&mut self, m: &Arc<dyn Model>, goal: &str, to: &str) -> Result<Option<Step>, Fault> {
        for _ in 0..=TRIES {
            let (messages, shape) = guide::mail(goal, to);
            let shape = Some(shape).filter(|_| m.guided());
            let answer = self.chat_held(m, messages, shape, 500, true, |_| {})?;
            let Some(v) = plan::object(&answer) else { continue };
            let of = |k: &str| v[k].as_str().map(str::trim).filter(|s| !s.is_empty());
            if let Some(step) = of("text").and_then(|text| web::draft(to, of("title").unwrap_or(""), text)) {
                return Ok(Some(Step { planned: true, ..step }));
            }
        }
        Ok(None)
    }

    fn plan_steps(&mut self, goal: &str) -> Result<bool, Fault> {
        let m = self.planner().or_else(|why| fail("no_model", why))?;
        self.note(format!("Working on it with {}. It looks at the screen before every step.", m.label()));
        let mine = self.person();
        let before = if mine { self.said_before(true) } else { vec![] };
        let before = &before[before.len().saturating_sub(3)..];
        let mut so_far: Vec<String> = self.lines.iter().map(|l| format!("{l}: done")).collect();
        let mut tried: HashSet<(String, u64)> = HashSet::new();
        let mut unknown: HashSet<String> = HashSet::new();
        let mut searched: HashSet<String> = HashSet::new();
        let mut around = self.around();
        let mut facts = Facts::default();
        let (mut misses, mut last_miss) = (0, String::new());
        // For a model that only picks: what was pressed already on each screen, and where scrolling was tried.
        let mut spent: HashMap<u64, (HashSet<String>, bool)> = HashMap::new();
        // Fields it has written in, by window, the words of each search, and what every window said.
        let mut typed: HashSet<(WindowId, String, String)> = HashSet::new();
        let (mut looked_up, mut no_search): (HashSet<Vec<String>>, bool) = (HashSet::new(), false);
        let mut gists: Vec<(u64, String)> = vec![];
        // The link that led to the window in front, and what the person said must not be done.
        let mut came_by = String::new();
        let forbidden = route::forbidden(goal);
        let (mut repeats, mut told_missing, mut told_doubt) = (0, false, false);
        let mut problem: Option<String> = None;
        // Pictures: whether they can be used at all, and the one for the next question.
        let (mut sees, mut picture) = (mine && m.skills().sees, String::new());
        // Something was done by a picture, so another one is needed to see what came of it.
        let (mut again, mut shown) = (false, 0);

        // Only the person's own requests get skills. The model chooses; what the words of the request point to is only a hint,
        // unless the person named it. A model on this computer is a small one, which does better with the skill in front of it.
        let sh = self.sh.clone();
        let skills: &[Recipe] = if mine { &sh.parts.recipes } else { &[] };
        let hint = recipe::pick(goal, skills);
        let mut skill = hint.filter(|_| m.skills().local || recipe::named(goal, skills).is_some());
        // A decision model says in a moment which skill fits; the planning model would take a whole turn for it.
        let quick = if skill.is_none() && !skills.is_empty() { self.which_skill(goal, skills) } else { None };
        let (mut hint, mut chosen, mut narrow) = (hint.filter(|_| skill.is_none() && quick.is_none()), quick.is_some(), true);
        skill = skill.or(quick);
        if let Some(r) = skill {
            self.note(format!("Using the skill \"{}\".", tame(&r.title, 60)));
        }
        // Writing a mail needs no planning, and nothing of the screen: the model finds the words, the rest is known.
        if let Some(to) = guide::mail_to(goal).filter(|_| mine) {
            if let Some(step) = self.write_mail(&m, goal, &to)? {
                let line = step.raw.clone();
                self.number += 1;
                self.sh.emit(Event::Step { job: self.job.id, number: self.number, of: self.number, text: line.clone() });
                self.step(step, None)?;
                if !self.live() {
                    return Ok(true);
                }
                if !guide::wants_sent(goal) {
                    let say = format!("I opened a draft to {to} in Gmail. It has not been sent: read it, and send it yourself if it is right.");
                    self.reply(&say);
                    self.remember(goal, &say, true);
                    return Ok(true);
                }
                self.page_settles(None)?;
                facts.opened = true;
                so_far.push(format!("{line}: done, it is filled in and only has to be sent"));
            }
        }
        'steps: for _ in 0..plan::MOST_STEPS {
            if misses >= MISSES {
                return fail("stuck", format!("{MISSES} steps in a row did not work, so I stopped. The last one: {last_miss}"));
            }
            let mut silent = None;
            let snap = if !narrow || skill.is_none_or(plan::needs_window) {
                match self.view() {
                    Err(Fault::Fail("screen", why)) if sees && self.live() => {
                        silent = Some(why);
                        None
                    }
                    other => other?,
                }
            } else {
                None
            };
            if let Some(why) = &silent {
                match self.picture(&*m) {
                    Ok(p) => picture = p,
                    Err(_) if self.job.stopped() => return Err(Fault::Stopped),
                    Err(no) => return fail("screen", format!("{why} A picture did not help either: {no}.")),
                }
                if !again {
                    self.note(format!("{} does not tell what is in its window, so I go by a picture of it.", tame(&self.app(), 40)));
                }
            }
            let bare = snap.as_ref().is_some_and(page::bare);
            // Where there is nothing to read, only a picture can tell what is there.
            if let Some(s) = snap.as_ref().filter(|s| sees && picture.is_empty() && page::bare(s)) {
                if tried.insert(("look".into(), s.fingerprint)) || again {
                    match self.picture(&*m) {
                        Ok(p) => picture = p,
                        Err(why) => so_far.push(format!("look: not possible, {why}")),
                    }
                }
            }
            // As good as a list of controls for telling whether anything has changed.
            let was = std::mem::replace(&mut shown, if picture.is_empty() { 0 } else { hash_of(&picture) });
            if again && was == shown && was != 0 {
                so_far.push("nothing at all has changed in the picture since that step".into());
            }
            again = false;
            // Only there a place in the picture is as good as it gets. Anywhere else the control itself is used.
            let mut pointing = sees && !picture.is_empty() && (silent.is_some() || bare);
            let (els, names) = snap.as_ref().filter(|s| !safety::terminal(&s.window.app)).map_or((vec![], vec![]), |s| plan::choices(goal, s));
            // The one on this computer may have stepped in for another one.
            let guided = mine && if self.fell_back { self.spare(&m).is_some_and(|s| s.guided()) } else { m.guided() };
            let here = snap.as_ref().map_or(0, |s| s.fingerprint);
            let place = snap.as_ref().map_or((0, String::new()), |s| (s.window.id, s.window.title.clone()));
            let used = Spent {
                pressed: spent.get(&here).map_or_else(HashSet::new, |u| (0..names.len()).filter(|i| u.0.contains(&names[*i])).collect()),
                scrolled: spent.get(&here).is_some_and(|u| u.1),
                typed: (0..names.len()).filter(|i| typed.contains(&(place.0, place.1.clone(), names[*i].clone()))).collect(),
                searched: no_search,
                came_by: came_by.clone(),
            };
            if let Some(s) = snap.as_ref().filter(|s| guided && !gists.iter().any(|g| g.0 == s.fingerprint)) {
                gists.push((here, guide::gist(goal, s)));
            }
            let now = gists.iter().find(|g| g.0 == here).map_or("", |g| g.1.as_str());
            let mut seen: Vec<String> = gists.iter().rev().filter(|g| g.0 != here && !g.1.is_empty() && g.1 != now).take(5).map(|g| g.1.clone()).collect();
            seen.reverse();
            let (mut tries, mut empty) = (1, 0);
            let next = loop {
                let turn = Turn {
                    request: goal, before, skills, hint, recipe: skill, narrow: narrow && skill.is_some(), sees, picture: !picture.is_empty(), pointing, snap: snap.as_ref(), els: &els, names: &names, so_far: &so_far,
                    around: Some(&around), seen: &seen, problem: problem.as_deref(),
                };
                let guide = guided && picture.is_empty();
                let (mut messages, shape) = if guide { guide::ask(&turn, &used) } else { (plan::ask_next(&turn), serde_json::Value::Null) };
                facts.saw(&messages[1].content);
                let answer = if guide {
                    guide::plain(&self.chat_held(&m, messages, Some(shape), 400, true, |_| {})?, &names)
                } else if picture.is_empty() {
                    self.chat(&m, messages, 400, true, |_| {})?
                } else {
                    messages[1].picture = picture.clone();
                    match self.chat_with(&m, messages, 400, |_| {}) {
                        // The name of a model can promise more than it does. Without the picture it may still answer.
                        Err(Fault::Fail("model", said)) => {
                            (sees, picture, pointing) = (false, String::new(), false);
                            if let Some(why) = &silent {
                                return fail("screen", format!("{why} So I showed {} a picture of it, but that did not work: {said}", m.label()));
                            }
                            so_far.push("look: this model cannot use pictures".into());
                            continue;
                        }
                        other => {
                            facts.pictured = true;
                            other?
                        }
                    }
                };
                if let Some(why) = plan::why(&answer) {
                    self.note(why);
                }
                // The job needs more than the skill is for: go on with everything there is to see. What the model chose itself stays
                // as advice, what only the words had chosen is put away.
                if let Some(r) = skill.filter(|r| narrow && !guide && plan::action(&answer).is_some_and(|a| !r.allows(&a))) {
                    self.note(format!("The skill \"{}\" does not cover this, so I go on without it.", tame(&r.title, 60)));
                    if chosen {
                        narrow = false;
                    } else {
                        skill = None;
                    }
                    continue 'steps;
                }
                let read = plan::read(&answer, &els, &names).and_then(|n| match n {
                    Next::Step { step, .. } if (step.spot.is_some() || step.here) && !pointing => Err("a place in a picture cannot be used here: press a control from the list".into()),
                    other => Ok(other),
                });
                match read {
                    Ok(next) => break next,
                    // No JSON at all: the model did not understand the job. Some services take another one for every question.
                    Err(why) if empty + 1 < TRIES && !answer.contains('{') => {
                        empty += 1;
                        problem = Some(why);
                    }
                    Err(why) if tries >= TRIES || !answer.contains('{') => return fail("bad_plan", format!("The planning model's answer could not be used three times in a row ({why}), so I stopped.")),
                    Err(why) => {
                        tries += 1;
                        problem = Some(why);
                    }
                }
            };
            (problem, picture) = (None, String::new());
            let pressed;
            let (mut step, control) = match next {
                Next::Skill(name) => {
                    hint = None;
                    let wanted = key(&name);
                    match skills.iter().find(|r| key(&r.name) == wanted || key(&r.title) == wanted) {
                        Some(r) if skill.is_some_and(|s| s.name == r.name) => {
                            misses += 1;
                            last_miss = "the model kept loading the same skill.".into();
                            so_far.push(format!("load the skill {}: it is in use already, take the next step", r.name));
                        }
                        Some(r) => {
                            self.note(format!("Using the skill \"{}\".", tame(&r.title, 60)));
                            so_far.push(format!("load the skill {}: done, its instructions are in the rules now", r.name));
                            (skill, chosen, narrow) = (Some(r), true, true);
                        }
                        None => {
                            misses += 1;
                            last_miss = format!("there is no skill called \"{}\".", tame(&name, 60));
                            let all = skills.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", ");
                            so_far.push(format!("load the skill {}: there is none of that name. The skills are: {all}", tame(&name, 60)));
                        }
                    }
                    continue;
                }
                Next::Look => {
                    let screen = snap.as_ref().map_or(0, |s| s.fingerprint);
                    let got = match () {
                        _ if !sees => Err("pictures cannot be used here".into()),
                        _ if !tried.insert(("look".into(), screen)) => Err("nothing has changed since the last picture, so take another step".into()),
                        _ => self.picture(&*m),
                    };
                    match got {
                        Ok(p) => {
                            picture = p;
                            so_far.push("look: a picture was taken".into());
                        }
                        Err(why) => {
                            misses += 1;
                            so_far.push(format!("look: not possible, {why}"));
                            last_miss = why;
                        }
                    }
                    continue;
                }
                // It was looking for something, and what was found is the answer.
                Next::Done(say) if say.is_empty() && mine && so_far.len() == 1 && !searched.is_empty() => {
                    self.tell_found();
                    return Ok(true);
                }
                Next::Done(say) => {
                    // Each of the two checks sends the model back once. After that its word counts.
                    let missing = if told_missing { None } else { route::missing(goal, &facts, &say) };
                    let doubt = if told_doubt || missing.is_some() { None } else { route::doubt(goal, &say, &facts) };
                    (told_missing, told_doubt) = (told_missing || missing.is_some(), told_doubt || doubt.is_some());
                    if let Some(why) = missing.or(doubt) {
                        problem = Some(why);
                        continue;
                    }
                    if say.is_empty() {
                        self.note("The model says the task is done.");
                    } else {
                        self.reply(&say);
                        if mine {
                            self.remember(goal, &say, true);
                        }
                    }
                    return Ok(true);
                }
                Next::Ask(question) => {
                    if !mine {
                        return fail("unclear", format!("The model needs to know: {question}"));
                    }
                    self.remember(goal, &question, true);
                    lock(&self.sh.talk).waiting = Some((Instant::now(), Waiting::Task(goal.into(), question.clone())));
                    self.reply(&question);
                    return Ok(true);
                }
                Next::Cannot(say) => return fail("cannot", if say.is_empty() { "The model could not go on.".into() } else { format!("I could not finish this: {say}") }),
                Next::Step { step, control } => {
                    pressed = control.map(|i| names[i].clone());
                    (step, control.map(|i| els[i].clone()))
                }
            };
            // It was told which skill fits and began without it: now it gets it. One that does not cover this step is no help.
            if let Some(h) = hint.take().filter(|h| skill.is_none() && plan::action_of(&step).is_some_and(|a| h.allows(a))) {
                self.note(format!("Using the skill \"{}\".", tame(&h.title, 60)));
                skill = Some(h);
            }
            // Models leave out which disk was meant.
            if let Some(f) = step.find.as_mut().filter(|f| f.within.is_empty()) {
                f.within = know::drive(goal).into_iter().map(|d| d.1).collect();
            }
            if let Some(f) = step.find.as_mut().filter(|f| f.within == [plan::EVERY_DISK]) {
                f.within.clear();
            }
            // Written out in our own words, never the model's.
            step.planned = true;
            // A small model puts more into a search than the person said. What they did not say is left out, so nobody has to ask.
            if guided && web::is_search(&step) {
                let text = step.raw.split('"').nth(1).unwrap_or("").to_string();
                match route::own_words(&self.own(), &text).and_then(|w| web::google(&w)) {
                    Some(s) => {
                        step = Step { planned: true, ..s };
                        let mut of = crate::words::words(&text);
                        of.sort();
                        if !looked_up.insert(of) {
                            no_search = true;
                            repeats += 1;
                            if repeats >= MISSES {
                                return fail("loop", "The model wanted to make the same search again and again, so I stopped.");
                            }
                            so_far.push(format!("search for \"{}\": not done again, it was made already. Use what it found, or search for something else later", tame(&text, 60)));
                            continue;
                        }
                    }
                    None => {
                        misses += 1;
                        last_miss = "the search had nothing to do with the request.".into();
                        so_far.push(format!("search for \"{}\": not done, because those are not words of the request", tame(&text, 60)));
                        continue;
                    }
                }
            }
            step.raw = match () {
                _ if step.spot.is_some() => format!("press \"{}\" in the picture", tame(&step.target, 60)),
                _ if step.here => format!("type \"{}\" where the cursor is", tame(&step.text, 80)),
                _ => as_line(&step, control.as_ref()).unwrap_or_else(|| step.name().into()),
            };
            again = pointing;
            // What the person ruled out is not even asked about: a yes given in a hurry must not undo it.
            let moves_switch = step.kind == Kind::Press && control.as_ref().is_some_and(route::switches) && route::only_looks(goal);
            if moves_switch {
                misses += 1;
                last_miss = format!("{} would change a setting, and you only asked about it.", step.raw);
                so_far.push(format!("{}: not done, it would change a setting and the person only wants to know. Whether it is on can be read in the list of controls", step.raw));
                continue;
            }
            let ruled_out = match step.kind {
                Kind::Press => route::forbids(&forbidden, &control.as_ref().map_or(step.target.clone(), crate::choose::label)),
                Kind::Keys => route::forbids_keys(&forbidden, &step.raw),
                _ => false,
            };
            if ruled_out {
                misses += 1;
                last_miss = format!("{} is something you said not to do.", step.raw);
                so_far.push(format!("{}: not done, because the person said not to do that. Say done when the rest is finished", step.raw));
                continue;
            }
            // A file is told by where it is: the numbers belong to one search only. Looking into a folder is not opening it.
            let file = if step.kind == Kind::File { lock(&self.sh.talk).found.get((step.times as usize).wrapping_sub(1)).map(|f| f.path.clone()) } else { None };
            if step.kind == Kind::File {
                let name = file.as_deref().map_or(format!("number {}", step.times), |p| format!("\"{}\"", tame(p.rsplit('\\').next().unwrap_or(""), 80)));
                step.raw = format!("{} {name}", if step.with == Some(With::Inside) { "look into" } else { "open" });
            }
            let mark = format!("{} {file:?} {:?} {:?} {:?}", step.raw, step.spot, control.as_ref().map(|e| (&e.automation_id, e.rect.x, e.rect.y)), step.text) + &step.find.as_ref().map_or(String::new(), |f| format!("{:?} {}", f.within, f.folders_only));
            // Small models ask for the same search again instead of saying what it found.
            if step.kind == Kind::Find && !searched.insert(format!("{} {:?}", step.target.to_lowercase(), step.find.as_ref().map(|f| (&f.within, f.folders_only)))) && mine {
                self.tell_found();
                return Ok(true);
            }
            let only_looks = step.with == Some(With::Inside) || step.kind == Kind::Know;
            let screen = if only_looks { 0 } else { snap.as_ref().map_or(0, |s| s.fingerprint) ^ shown };
            // The same thing once more is never done. The model hears why, and the second time the job ends.
            let again = if unknown.contains(&mark) {
                Some(("its outcome is not known", format!("The model wanted to repeat a step whose outcome is not known ({}), so I stopped.", step.raw)))
            } else if !tried.insert((mark.clone(), screen)) {
                Some(("it was done already and nothing has changed since", format!("The model repeated the same step on the same screen ({}), so I stopped.", step.raw)))
            } else {
                None
            };
            if let Some((why, end)) = again {
                repeats += 1;
                if repeats >= MISSES {
                    return fail("loop", end);
                }
                so_far.push(format!("{}: not done again, because {why}. Do something else, or say done", step.raw));
                continue;
            }
            if guided {
                let used = spent.entry(here).or_default();
                match step.kind {
                    Kind::Press => used.0.extend(pressed.clone()),
                    Kind::Scroll => used.1 = true,
                    _ => {}
                }
            }
            self.number += 1;
            // Only looking: what comes of it goes back to the model, which decides what to do with it.
            if only_looks {
                let (line, seen) = self.observe(&step)?;
                self.sh.emit(Event::Step { job: self.job.id, number: self.number, of: self.number, text: line.clone() });
                so_far.push(format!("{line}: {seen}"));
                continue;
            }
            self.sh.emit(Event::Step { job: self.job.id, number: self.number, of: self.number, text: step.raw.clone() });
            let line = step.raw.clone();
            let (looks, searches, opens) = (step.kind == Kind::Find, web::is_search(&step), step.kind == Kind::Open);
            let drafts = guided && step.text.starts_with(web::DRAFT) && !guide::wants_sent(goal);
            let (writes, presses) = (step.kind == Kind::Type, step.kind == Kind::Press);
            let travels = step.kind == Kind::Web || control.as_ref().is_some_and(|e| e.web && e.role == Role::Link && step.kind == Kind::Press);
            let named = (step.kind == Kind::Switch).then(|| step.target.clone());
            let sends = step.kind == Kind::Keys && step.keys.ends_with("enter") || step.kind == Kind::Press && (step.spot.is_some() && words(&step.target).iter().any(|w| w == "send") || control.as_ref().is_some_and(|e| words(&label(e)).iter().any(|w| w == "send")));
            let uses = !matches!(step.kind, Kind::Scroll | Kind::Wait | Kind::Find);
            let mut went = self.step(step, control.as_ref().map(|e| (Place::of(e), e.rect, How::Planned)));
            if travels && self.live() && matches!(went, Ok(Went::Done | Went::Unsure)) {
                // For a press the page has to become another one; what a search opens is in another window or tab anyway.
                let moved = self.page_settles(snap.as_ref().filter(|_| control.is_some()))?;
                if moved {
                    went = Ok(Went::Done);
                }
            }
            match went {
                Err(Fault::Fail("not_found", why)) if looks => {
                    // The numbers of an older list would point to nothing.
                    around.found.clear();
                    so_far.push(format!("{line}: {why}"));
                }
                Ok(_) if looks => {
                    around.found = lock(&self.sh.talk).found.iter().take(8).enumerate().map(|(i, f)| know::line(i + 1, f)).collect();
                    so_far.push(format!("{line}: {} found, see the files found", lock(&self.sh.talk).found.len()));
                }
                Ok(_) if !self.live() => {
                    self.note("The preview ends here: later steps depend on what this one changes.");
                    return Ok(true);
                }
                Ok(went) => {
                    // It is written and was not to be sent, so there is nothing left to work out.
                    if drafts {
                        let to = line.split(" to ").nth(1).and_then(|r| r.split(' ').next()).unwrap_or("them").to_string();
                        let say = format!("I opened a draft to {to} in Gmail. It has not been sent: read it, and send it yourself if it is right.");
                        self.reply(&say);
                        if mine {
                            self.remember(goal, &say, true);
                        }
                        return Ok(true);
                    }
                    // A search may help again once something else has been reached.
                    no_search &= !(presses || opens);
                    if presses || searches || opens {
                        came_by = pressed.clone().filter(|_| presses && travels).unwrap_or_default();
                    }
                    if let Some(field) = pressed.filter(|_| writes) {
                        typed.insert((place.0, place.1, field));
                    }
                    if searches {
                        (facts.searched, facts.opened) = (true, false);
                    } else {
                        facts.opened |= uses;
                        facts.sent |= sends;
                    }
                    let now = self.window.as_ref().filter(|_| travels).map_or(String::new(), |w| format!(", now in \"{}\"", tame(&w.title, 80)));
                    if went == Went::Unsure {
                        unknown.insert(mark);
                        so_far.push(format!("{line}: outcome unknown, nothing visible changed, do not repeat it"));
                    } else {
                        (misses, repeats) = (0, 0);
                        so_far.push(format!("{line}: done{now}"));
                    }
                }
                Err(Fault::Stale) => {
                    misses += 1;
                    last_miss = "the screen kept changing.".into();
                    so_far.push(format!("{line}: not done, the screen changed first"));
                }
                Err(Fault::Fail(code, why)) if WORKABLE.contains(&code) => {
                    // Started, but not seen: a second one would only make it worse.
                    if opens && code == "no_window" {
                        unknown.insert(mark);
                    }
                    misses += 1;
                    self.note(why.clone());
                    // Offered again, the same window would only be tried again.
                    if let Some(name) = named.filter(|_| code == "not_found") {
                        around.windows.retain(|w| *w != name);
                        so_far.push(format!("{line}: did not work, there is no such window. A search or a website needs none: take that step directly"));
                    } else {
                        so_far.push(format!("{line}: did not work: {why}"));
                    }
                    last_miss = why;
                }
                Err(f) => return Err(f),
            }
            if self.job.stopped() {
                return Err(Fault::Stopped);
            }
        }
        fail("too_long", format!("I stopped after {} planned steps. Say how to go on, or give a smaller task.", plan::MOST_STEPS))
    }

    /// After a search that a rule has done: a few words on what the page shows. Whatever goes wrong here, the search itself is done,
    /// so nothing is said about it. False only when it was stopped.
    pub(super) fn brief(&mut self) -> bool {
        if !self.live() || !self.person() || self.job.background {
            return true;
        }
        let Ok(m) = self.planner() else { return true };
        let settled = self.page_settles(None);
        if let (Ok(_), Ok(Some(snap))) = (settled, self.view()) {
            self.state(State::Thinking);
            let (messages, most) = (plan::ask_brief(&self.said, &snap), self.sh.limits.brief);
            let (job, late) = (self.job.clone(), Instant::now() + most);
            let out = self.sh.aside_for(&self.job, most, move || m.chat(&messages, 300, &mut |_| !job.stopped() && Instant::now() < late));
            if let Some(Ok(Ok(text))) = out {
                let text = plan::spoken(&text);
                if !text.is_empty() && !self.job.stopped() {
                    self.reply(&text);
                    self.remember(&self.said, &text, true);
                }
            }
        }
        !self.job.stopped()
    }
}

fn hash_of(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    text.hash(&mut h);
    h.finish().max(1)
}
