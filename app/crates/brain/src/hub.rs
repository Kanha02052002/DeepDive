//! What the worker threads share: waiting jobs, questions, who is using which window. Threads sleep on one bell.

use crate::choose::How;
use crate::log::Log;
use crate::memory::{Learned, Memory};
use crate::steps::{Kind, Step};
use crate::undo::Journal;
use crate::Parts;
use deepdive_types::{config::Config, Event, FoundFile, From, JobId, Mode, Role, Search, State, WindowId};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const MOST_JOBS: usize = 3;

/// How long things may take. Tests use shorter ones.
#[derive(Clone, Copy)]
pub struct Limits {
    /// For a control to be there at the first step, and later, when the app may still be reacting.
    pub first: Duration,
    pub later: Duration,
    /// One wait for the window to settle.
    pub settle: Duration,
    /// For a program that does not respond.
    pub hung: Duration,
    /// Between the two looks that must agree.
    pub twice: Duration,
    /// For the pointer on the screen to reach a control before the control is used.
    pub reach: Duration,
    /// For something to change after an action.
    pub change: Duration,
    pub launch: Duration,
    /// For looking through the disks: at least this long once something good was found, and at most.
    pub files: (Duration, Duration),
    pub ask: Duration,
    /// While watching for something: the least time between looks, and the longest time without one. The second is only
    /// for a change that came between a look and the start of listening.
    pub watch: (Duration, Duration),
    pub until: Duration,
    pub aside: Duration,
    /// For the few words about the results of a search. Later than that, nobody waits for them.
    pub brief: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        let ms = Duration::from_millis;
        Self {
            first: ms(3000), later: ms(10_000), settle: ms(1500), hung: ms(30_000), twice: ms(40), reach: ms(380), change: ms(1500), launch: ms(10_000), files: (ms(2500), ms(20_000)), ask: ms(600_000),
            watch: (ms(50), ms(15_000)), until: ms(300_000), aside: ms(4 * 3_600_000), brief: ms(20_000),
        }
    }
}

pub struct Job {
    pub id: JobId,
    pub background: bool,
    stop: AtomicBool,
    why: Mutex<String>,
    /// It has opened the last thing it was asked for and only waits to see it, so the person's hands cannot get in its way.
    pub waits: AtomicBool,
}

impl Job {
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
    pub fn why(&self) -> String {
        lock(&self.why).clone()
    }
}

const ANSWERS: [&[&str]; 2] = [&["yes", "yes please", "ok", "okay", "go ahead", "do it", "sure", "yep"], &["no", "no thanks", "nope", "don t", "no don t"]];

pub struct Request {
    pub text: String,
    pub mode: Mode,
    pub window: Option<WindowId>,
    pub from: From,
    /// The sender's own mark, repeated in `Event::Started`.
    pub tag: String,
    /// A file the person picked, and whether it is only to be shown in its folder. Then `text` is only for show.
    pub file: Option<(String, bool)>,
    /// An app the person picked, by its exact name. Then too.
    pub app: Option<String>,
}

pub enum Task {
    Run(Request, Arc<Job>),
    Undo(u32, Arc<Job>),
    /// Look at the window in front already, because a request is about to come.
    Look,
}

struct Question {
    job: JobId,
    yes: Option<bool>,
    /// Someone said "yes" in words, which does not say which question it answers.
    vague: bool,
}

#[derive(Default)]
struct Inner {
    tasks: VecDeque<Task>,
    jobs: BTreeMap<JobId, (Arc<Job>, State)>,
    questions: HashMap<u64, Question>,
    claims: HashMap<WindowId, JobId>,
    workers: usize,
    quit: bool,
}

/// An unsure pick the person said no to, in case they name the right one next.
pub struct Rejected {
    pub step: Step,
    pub app: String,
    pub at: Instant,
    /// They were asked and said no; otherwise it was only shown in a preview.
    pub refused: bool,
}

/// What DeepDive asked back, so that the next thing said is taken as the answer.
#[derive(Clone)]
pub enum Waiting {
    /// One of these apps.
    App(Vec<String>),
    /// One of the controls with these names, and the step that was meant for it.
    Control(String, Vec<String>),
    /// The planning model wanted to know something: the whole task, and its question.
    Task(String, String),
}

/// One request and what came of it, in words.
#[derive(Clone)]
pub struct Said {
    pub at: Instant,
    pub person: String,
    pub answer: String,
    /// The answer tells what was on the screen, so it goes only to a model that may see the screen.
    pub seen: bool,
}

/// What was talked about lately. Only in memory, only the person's own requests, and forgotten after a while.
#[derive(Default)]
pub struct Talk {
    pub said: VecDeque<Said>,
    pub found: Vec<FoundFile>,
    /// When that was.
    pub looked: Option<Instant>,
    /// The search that gave them, to go on with.
    pub search: Option<(Search, String)>,
    pub waiting: Option<(Instant, Waiting)>,
    pub question: Option<String>,
    pub last: Option<Last>,
}

/// The step that was done last, which "it", "again" and "the other one" are about.
#[derive(Clone)]
pub struct Last {
    pub at: Instant,
    pub raw: String,
    pub kind: Kind,
    /// The control that was used, and whether it was on afterwards.
    pub control: Option<(Role, String, Option<bool>)>,
}

pub struct Shared {
    pub talk: Mutex<Talk>,
    pub parts: Parts,
    pub config: Mutex<Config>,
    pub memory: Memory,
    pub log: Log,
    pub limits: Limits,
    pub journal: Mutex<Journal>,
    /// The steps of the last live request, as text.
    pub last_steps: Mutex<Vec<String>>,
    pub rejected: Mutex<Option<Rejected>>,
    pub last_learned: Mutex<Option<Learned>>,
    pub log_broken: AtomicBool,
    shown: Mutex<State>,
    inner: Mutex<Inner>,
    bell: Condvar,
}

/// A panic in one job must not take the others down with it.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

static JOBS: AtomicU32 = AtomicU32::new(0);
static QUESTIONS: AtomicU64 = AtomicU64::new(0);

/// Stands for the front window and the person's own mouse and keyboard, which one job at a time may use.
pub const FRONT: WindowId = -1;

impl Shared {
    pub fn new(parts: Parts, limits: Limits, home: PathBuf) -> Self {
        Self {
            talk: Mutex::default(),
            config: Mutex::new(parts.config.clone()),
            memory: Memory::new(home.clone()),
            log: Log::new(&home),
            parts,
            limits,
            journal: Mutex::default(),
            last_steps: Mutex::default(),
            rejected: Mutex::default(),
            last_learned: Mutex::default(),
            log_broken: AtomicBool::new(false),
            shown: Mutex::default(),
            inner: Mutex::default(),
            bell: Condvar::new(),
        }
    }

    pub fn emit(&self, e: Event) {
        (self.parts.emit)(e);
    }

    pub fn new_job(&self, background: bool) -> Arc<Job> {
        let job = Arc::new(Job { id: JOBS.fetch_add(1, Ordering::Relaxed) + 1, background, stop: AtomicBool::new(false), why: Mutex::default(), waits: AtomicBool::new(false) });
        lock(&self.inner).jobs.insert(job.id, (job.clone(), State::Ready));
        job
    }

    pub fn end_job(&self, job: &Job) {
        {
            let mut i = lock(&self.inner);
            i.jobs.remove(&job.id);
            i.claims.retain(|_, j| *j != job.id);
            i.questions.retain(|_, q| q.job != job.id);
        }
        self.bell.notify_all();
        self.show_state();
    }

    /// Background jobs that are running, this one included.
    pub fn background_jobs(&self) -> usize {
        lock(&self.inner).jobs.values().filter(|j| j.0.background).count()
    }

    pub fn set_state(&self, job: &Job, state: State) {
        if let Some(j) = lock(&self.inner).jobs.get_mut(&job.id) {
            j.1 = state;
        }
        self.show_state();
    }

    /// The foreground job's state, or the most pressing one of the background jobs. A background question never hides that
    /// the foreground is acting, because the person's own mouse and keys must keep stopping it.
    fn show_state(&self) {
        let mut shown = lock(&self.shown);
        let now = {
            let i = lock(&self.inner);
            let of = |background| i.jobs.values().filter(move |j| j.0.background == background).map(|j| j.1).filter(|s| *s != State::Ready);
            let rank = |s: &State| [State::Thinking, State::Waiting, State::Acting, State::Asking].iter().position(|r| r == s);
            of(false).next().or_else(|| of(true).max_by_key(rank)).unwrap_or(State::Ready)
        };
        if *shown != now {
            *shown = now;
            self.emit(Event::State { state: now });
        }
    }

    pub fn add(&self, task: Task) {
        {
            let mut i = lock(&self.inner);
            if i.quit || matches!(task, Task::Look) && !i.tasks.is_empty() {
                return;
            }
            i.tasks.push_back(task);
        }
        self.bell.notify_all();
    }

    /// Sleeps until there is something to do; `None` when it is time to end.
    pub fn next(&self) -> Option<Task> {
        let mut i = self.bell.wait_while(lock(&self.inner), |i| i.tasks.is_empty() && !i.quit).unwrap_or_else(|e| e.into_inner());
        if i.quit { None } else { i.tasks.pop_front() }
    }

    pub fn stop(&self, which: impl Fn(&Job) -> bool, why: &str) {
        {
            let i = lock(&self.inner);
            for (job, _) in i.jobs.values().filter(|j| which(&j.0)) {
                if !job.stopped() {
                    *lock(&job.why) = why.into();
                    job.stop.store(true, Ordering::SeqCst);
                }
            }
        }
        self.bell.notify_all();
    }

    pub fn quit(&self) {
        lock(&self.inner).quit = true;
        self.stop(|_| true, "DeepDive is closing");
    }
    pub fn quitting(&self) -> bool {
        lock(&self.inner).quit
    }

    pub fn worker_begins(&self) {
        lock(&self.inner).workers += 1;
    }
    pub fn worker_ends(&self) {
        lock(&self.inner).workers -= 1;
        self.bell.notify_all();
    }
    pub fn wait_for_workers(&self, limit: Duration) {
        drop(self.bell.wait_timeout_while(lock(&self.inner), limit, |i| i.workers > 0));
    }

    /// Sleeps while `blocked`, up to `limit`. True when it is no longer blocked, false when stopped or out of time.
    fn sleep(&self, job: &Job, limit: Duration, mut blocked: impl FnMut(&mut Inner) -> bool) -> bool {
        let end = Instant::now() + limit;
        let mut i = lock(&self.inner);
        loop {
            if job.stopped() {
                return false;
            }
            if !blocked(&mut i) {
                return true;
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            i = self.bell.wait_timeout(i, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Waits this long, or until the job is stopped.
    pub fn nap(&self, job: &Job, time: Duration) {
        self.sleep(job, time, |_| true);
    }

    /// Takes a window for this job, giving up any other it had, so two jobs never act on one window at once and none waits
    /// for a window while holding another. False when stopped first.
    pub fn claim(&self, job: &Job, window: WindowId, waiting: impl FnOnce(JobId)) -> bool {
        let holder = {
            let mut i = lock(&self.inner);
            i.claims.retain(|w, j| *j != job.id || *w == window || window == FRONT);
            i.claims.get(&window).copied().filter(|j| *j != job.id)
        };
        self.bell.notify_all();
        if let Some(other) = holder {
            waiting(other);
        }
        self.sleep(job, Duration::from_secs(86_400), |i| *i.claims.entry(window).or_insert(job.id) != job.id)
    }

    pub fn give_back(&self, job: &Job, window: WindowId) {
        lock(&self.inner).claims.retain(|w, j| *j != job.id || *w != window);
        self.bell.notify_all();
    }

    /// Asks the person and waits. `None` when stopped or nobody answered in time. Only an answer with this question's own id
    /// counts, so a late "yes" can never approve something else.
    pub fn ask(&self, job: &Job, question: String, reason: String) -> Option<bool> {
        let id = QUESTIONS.fetch_add(1, Ordering::Relaxed) + 1;
        lock(&self.inner).questions.insert(id, Question { job: job.id, yes: None, vague: false });
        self.set_state(job, State::Asking);
        self.emit(Event::Ask { job: job.id, ask: id, question, reason });
        let end = Instant::now() + self.limits.ask;
        loop {
            let mut vague = false;
            let mut answer = None;
            let went = self.sleep(job, end.saturating_duration_since(Instant::now()), |i| {
                let Some(q) = i.questions.get_mut(&id) else { return false };
                vague = std::mem::take(&mut q.vague);
                answer = q.yes;
                answer.is_none() && !vague
            });
            if went && vague && answer.is_none() {
                self.emit(Event::Note { job: job.id, text: "To approve, use the Yes button: a spoken or typed \"yes\" does not say which question it answers.".into(), problem: false });
                continue;
            }
            lock(&self.inner).questions.remove(&id);
            return answer.filter(|_| went);
        }
    }

    pub fn answer(&self, ask: u64, yes: bool) {
        if let Some(q) = lock(&self.inner).questions.get_mut(&ask) {
            q.yes.get_or_insert(yes);
        }
        self.bell.notify_all();
    }

    /// Is the person's own foreground work running, or about to?
    pub fn busy(&self) -> bool {
        lock(&self.inner).jobs.values().any(|j| !j.0.background && !j.0.stopped())
    }

    /// Is a question of the foreground job open?
    pub fn asking(&self) -> bool {
        let i = lock(&self.inner);
        i.questions.values().any(|q| q.yes.is_none() && i.jobs.get(&q.job).is_some_and(|j| !j.0.background))
    }

    /// The person typed or said something while a question of the foreground job is open. Anything but "yes" means no, and
    /// true means it was only an answer.
    pub fn said_while_asking(&self, text: &str) -> bool {
        let said = crate::words::key(text);
        let [yes, no] = ANSWERS.map(|a| a.contains(&said.as_str()));
        let mut any = false;
        {
            let mut i = lock(&self.inner);
            let Inner { jobs, questions, .. } = &mut *i;
            for q in questions.values_mut().filter(|q| q.yes.is_none() && jobs.get(&q.job).is_some_and(|j| !j.0.background)) {
                any = true;
                if yes {
                    q.vague = true;
                } else {
                    q.yes = Some(false);
                }
            }
        }
        self.bell.notify_all();
        any && (yes || no)
    }

    /// Words that can only be an answer, not a new request.
    pub fn plain_answer(text: &str) -> bool {
        ANSWERS.iter().any(|a| a.contains(&crate::words::key(text).as_str()))
    }

    /// Runs something slow on another thread, so that stopping never has to wait for it. `None` when stopped: whatever it
    /// says later is dropped.
    pub fn aside<T: Send + 'static>(self: &Arc<Self>, job: &Job, work: impl FnOnce() -> T + Send + 'static) -> Option<Result<T, String>> {
        self.aside_for(job, Duration::from_secs(86_400), work)
    }

    /// The same, but it may take only this long. `None` also when it is late.
    pub fn aside_for<T: Send + 'static>(self: &Arc<Self>, job: &Job, most: Duration, work: impl FnOnce() -> T + Send + 'static) -> Option<Result<T, String>> {
        let slot = Arc::new(Mutex::new(None));
        let (put, sh) = (slot.clone(), self.clone());
        let started = std::thread::Builder::new().name("deepdive-model".into()).spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).map_err(|_| "the model part failed".to_string());
            *lock(&put) = Some(result);
            drop(lock(&sh.inner));
            sh.bell.notify_all();
        });
        if let Err(e) = started {
            return Some(Err(e.to_string()));
        }
        self.sleep(job, most, |_| lock(&slot).is_none());
        if job.stopped() { None } else { lock(&slot).take() }
    }
}

pub fn unsure(how: How) -> bool {
    matches!(how, How::Model(p) if p < crate::choose::MIN_CONFIDENCE)
}
