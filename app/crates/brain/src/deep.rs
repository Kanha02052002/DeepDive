//! Whole tasks: the planning model says one step, it is checked and done, what came of it goes back, and so on until the model has
//! something to tell the person. What a weaker model gets wrong is caught here where plain code can see it, and said back to it.
//!
//! It is part of `run`, so that every step goes through the same checks and questions as one the person typed.

use super::*;
use crate::plan::{Around, Next, Turn};
use crate::recipe::{self, Recipe};
use crate::route::Facts;
use std::collections::HashSet;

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

    /// Does this planned step follow from the person's own words? Theirs only, now and just before.
    pub(super) fn follows(&self, step: &Step, el: Option<&Element>) -> bool {
        if !step.planned || !self.person() || el.is_some() && !page::is_browser(&self.app()) {
            return false;
        }
        let mut own = words(&self.said);
        own.extend(lock(&self.sh.talk).said.iter().filter(|s| s.at.elapsed() < FRESH).flat_map(|s| words(&s.person)));
        route::follows(&own, step, el)
    }

    // ---- looking -------------------------------------------------------------------------------------------------

    /// The window in use, if there is one that may be read. A blocked one is as good as none: it is not even looked at.
    fn view(&mut self) -> Result<Option<Snapshot>, Fault> {
        if self.window.is_none() || safety::blocked(&self.app(), &self.rules()).is_some() {
            return Ok(None);
        }
        match self.glance() {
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
        let snap = self.snapshot().map_err(said)?;
        if snap.elements.iter().any(|e| e.password || (e.focused || e.filled) && safety::secret(e)) {
            return Err("the window has a place for a password or a card, so no picture is taken".into());
        }
        trace::log("look", format!("a picture of {}", snap.window.app));
        self.w.screen.picture(id).map_err(|e| e.to_string())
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
        let (mut repeats, mut told_missing, mut told_doubt) = (0, false, false);
        let mut problem: Option<String> = None;
        // Pictures: whether they can be used at all, and the one for the next question.
        let (mut sees, mut picture) = (mine && m.skills().sees, String::new());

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
        'steps: for _ in 0..plan::MOST_STEPS {
            if misses >= MISSES {
                return fail("stuck", format!("{MISSES} steps in a row did not work, so I stopped. The last one: {last_miss}"));
            }
            let snap = if !narrow || skill.is_none_or(plan::needs_window) { self.view()? } else { None };
            // Where there is nothing to read, only a picture can tell what is there.
            if let Some(s) = snap.as_ref().filter(|s| sees && picture.is_empty() && page::bare(s)) {
                if tried.insert(("look".into(), s.fingerprint)) {
                    match self.picture(&*m) {
                        Ok(p) => picture = p,
                        Err(why) => so_far.push(format!("look: not possible, {why}")),
                    }
                }
            }
            let (els, names) = snap.as_ref().map_or((vec![], vec![]), |s| plan::choices(goal, s));
            let mut tries = 1;
            let next = loop {
                let turn = Turn {
                    request: goal, before, skills, hint, recipe: skill, narrow: narrow && skill.is_some(), sees, picture: !picture.is_empty(), snap: snap.as_ref(), els: &els, names: &names, so_far: &so_far,
                    around: Some(&around), problem: problem.as_deref(),
                };
                let mut messages = plan::ask_next(&turn);
                facts.saw(&messages[1].content);
                let answer = if picture.is_empty() {
                    self.chat(&m, messages, 400, true, |_| {})?
                } else {
                    messages[1].picture = picture.clone();
                    match self.chat_with(&m, messages, 400, |_| {}) {
                        // The name of a model can promise more than it does. Without the picture it may still answer.
                        Err(Fault::Fail("model", _)) => {
                            (sees, picture) = (false, String::new());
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
                if let Some(r) = skill.filter(|r| narrow && plan::action(&answer).is_some_and(|a| !r.allows(&a))) {
                    self.note(format!("The skill \"{}\" does not cover this, so I go on without it.", tame(&r.title, 60)));
                    if chosen {
                        narrow = false;
                    } else {
                        skill = None;
                    }
                    continue 'steps;
                }
                match plan::read(&answer, &els, &names) {
                    Ok(next) => break next,
                    Err(why) if tries >= TRIES => return fail("bad_plan", format!("The planning model's answer could not be used three times in a row ({why}), so I stopped.")),
                    Err(why) => {
                        tries += 1;
                        problem = Some(why);
                    }
                }
            };
            (problem, picture) = (None, String::new());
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
                Next::Step { step, control } => (step, control.map(|i| els[i].clone())),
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
            step.raw = as_line(&step, control.as_ref()).unwrap_or_else(|| step.name().into());
            // A file is told by where it is: the numbers belong to one search only. Looking into a folder is not opening it.
            let file = if step.kind == Kind::File { lock(&self.sh.talk).found.get((step.times as usize).wrapping_sub(1)).map(|f| f.path.clone()) } else { None };
            if step.kind == Kind::File {
                let name = file.as_deref().map_or(format!("number {}", step.times), |p| format!("\"{}\"", tame(p.rsplit('\\').next().unwrap_or(""), 80)));
                step.raw = format!("{} {name}", if step.with == Some(With::Inside) { "look into" } else { "open" });
            }
            let mark = format!("{} {file:?} {:?} {:?}", step.raw, control.as_ref().map(|e| (&e.automation_id, e.rect.x, e.rect.y)), step.text) + &step.find.as_ref().map_or(String::new(), |f| format!("{:?} {}", f.within, f.folders_only));
            // Small models ask for the same search again instead of saying what it found.
            if step.kind == Kind::Find && !searched.insert(format!("{} {:?}", step.target.to_lowercase(), step.find.as_ref().map(|f| (&f.within, f.folders_only)))) && mine {
                self.tell_found();
                return Ok(true);
            }
            let only_looks = step.with == Some(With::Inside) || step.kind == Kind::Know;
            let screen = if only_looks { 0 } else { snap.as_ref().map_or(0, |s| s.fingerprint) };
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
            let travels = step.kind == Kind::Web || control.as_ref().is_some_and(|e| e.web && e.role == Role::Link && step.kind == Kind::Press);
            let named = (step.kind == Kind::Switch).then(|| step.target.clone());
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
                    if searches {
                        (facts.searched, facts.opened) = (true, false);
                    } else {
                        facts.opened |= uses;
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
