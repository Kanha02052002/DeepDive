//! Decides what to do and in which order: steps, safety rules, choosing, the run loop, undo, logs and memory.
//! No Windows calls: everything on screen goes through `types::Screen`, everything a model says through `types::Model`.

mod choose;
mod everyday;
#[cfg(test)]
mod fake;
mod guide;
mod hub;
mod know;
mod log;
mod memory;
mod page;
mod plan;
mod recipe;
mod route;
mod run;
mod safety;
mod say;
mod sense;
mod steps;
#[cfg(test)]
mod tests;
mod undo;
mod watch;
mod web;
mod words;

pub use log::HistoryRow;
pub use recipe::{load as load_skills, Recipe};

use deepdive_types::{config, config::Config, Command, Event, From, Model, Screen, ScreenError};
use hub::{lock, Limits, Request, Shared, Task};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub type MakeScreen = Arc<dyn Fn() -> Result<Box<dyn Screen>, ScreenError> + Send + Sync>;

pub struct Parts {
    pub config: Config,
    /// Called on the thread that will use the screen.
    pub screen: MakeScreen,
    pub choose: Arc<dyn Model>,
    pub plan: Option<Arc<dyn Model>>,
    /// Steps in when one of the others fails. On this computer, so that nothing goes anywhere the person did not choose.
    pub fallback: Option<Arc<dyn Model>>,
    /// Know-how for the planning model, from the skill folders.
    pub recipes: Vec<Recipe>,
    /// Called from worker threads, one event at a time per job. It should return quickly.
    pub emit: Arc<dyn Fn(Event) + Send + Sync>,
}

/// The way to talk to the workers. All clones are the same one.
#[derive(Clone)]
pub struct Handle {
    sh: Arc<Shared>,
}

pub fn start(parts: Parts) -> Handle {
    start_with(parts, Limits::default(), config::home())
}

fn start_with(parts: Parts, limits: Limits, home: PathBuf) -> Handle {
    let sh = Arc::new(Shared::new(parts, limits, home));
    let days = lock(&sh.config).keep_logs_days;
    let worker = sh.clone();
    spawn(&sh, "deepdive-work", move || {
        worker.log.tidy(days);
        run::foreground(worker);
    });
    Handle { sh }
}

/// Every thread is counted, so that closing can wait for all of them.
fn spawn(sh: &Arc<Shared>, name: &str, work: impl FnOnce() + Send + 'static) {
    struct Count(Arc<Shared>);
    impl Drop for Count {
        fn drop(&mut self) {
            self.0.worker_ends();
        }
    }
    sh.worker_begins();
    let count = Count(sh.clone());
    let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
        let _count = count;
        work();
    });
}

fn start_background(sh: &Arc<Shared>, r: Request) {
    let job = sh.new_job(true);
    let (among, me) = (sh.background_jobs(), sh.clone());
    spawn(sh, "deepdive-job", move || run::background(me, r, job, among));
}

impl Handle {
    /// Never waits, so it may be called from a window's own thread.
    pub fn send(&self, c: Command) {
        let sh = &self.sh;
        if sh.quitting() {
            return;
        }
        match c {
            Command::Run { request, mode, window, mut background, from, tag } => {
                if from == From::Person {
                    // "No, don't" answers an open question; without one it is a way of saying stop.
                    let answers = hub::Shared::plain_answer(&request) && sh.asking();
                    match sense::stops(&request).filter(|_| !answers) {
                        Some(sense::Stop::All) => return sh.stop(|_| true, "you said so"),
                        Some(sense::Stop::This) if sh.busy() => return sh.stop(|j| !j.background, "you said so"),
                        _ => {}
                    }
                    // "Actually click Italic instead" takes the place of what is running.
                    if sense::replaces(&request) && sh.busy() && !sh.asking() {
                        sh.stop(|j| !j.background, "you wanted something else");
                        background = false;
                    }
                    // While a question is open, saying anything else means no, and only the button means yes.
                    // Work that goes on beside it does not answer it, but "no" does, however it was sent.
                    if (!background || hub::Shared::plain_answer(&request)) && sh.said_while_asking(&request) {
                        return;
                    }
                }
                let r = Request { text: request, mode, window, from, tag, file: None, app: None };
                if background {
                    start_background(sh, r);
                } else {
                    let job = sh.new_job(false);
                    sh.add(Task::Run(r, job));
                }
            }
            Command::File { path, show, mode } => {
                let name = path.rsplit('\\').next().unwrap_or("").to_string();
                let r = Request { text: if show { format!("show {name}") } else { format!("open {name}") }, mode, window: None, from: From::Person, tag: String::new(), file: Some((path, show)), app: None };
                let job = sh.new_job(false);
                sh.add(Task::Run(r, job));
            }
            Command::App { name, mode } => {
                let r = Request { text: format!("open {name}"), mode, window: None, from: From::Person, tag: String::new(), file: None, app: Some(name) };
                let job = sh.new_job(false);
                sh.add(Task::Run(r, job));
            }
            Command::Answer { ask, yes } => sh.answer(ask, yes),
            Command::Stop { job } => sh.stop(|j| job.is_none_or(|id| id == j.id), ""),
            Command::Undo { count } => {
                let job = sh.new_job(false);
                sh.add(Task::Undo(count, job));
            }
            Command::Listen { on } => {
                if on {
                    sh.add(Task::Look);
                }
            }
            Command::Reload => {
                // The models are fixed when the brain starts; everything else applies from the next step.
                match Config::load() {
                    Ok(c) => {
                        sh.log.tidy(c.keep_logs_days);
                        *lock(&sh.config) = c;
                    }
                    Err(e) => sh.emit(Event::Note { job: 0, text: format!("The settings file has a mistake, so the old settings stay in use: {e}"), problem: true }),
                }
            }
            Command::TryVoice | Command::TryName { .. } => {} // the voice is not the brain's business
            Command::Quit => sh.quit(),
        }
    }

    /// The person took over: foreground work stops, background jobs go on. `why` completes "Stopped because".
    /// While `State::Asking` is shown, moving the mouse is how people answer, so do not call this for it then.
    pub fn takeover(&self, why: &str) {
        self.sh.stop(|j| !j.background, why);
    }

    /// The same for the mouse and ordinary keys. A job that only waits for what it has opened goes on: there is nothing left
    /// for it to do that the person could disturb, and they have often just pressed "Do it" with that mouse.
    pub fn hands(&self, why: &str) {
        self.sh.stop(|j| !j.background && !j.waits.load(std::sync::atomic::Ordering::SeqCst), why);
    }

    /// Stops everything and waits for the workers to end, but not for ever.
    pub fn close(self) {
        self.sh.quit();
        self.sh.wait_for_workers(Duration::from_secs(2));
    }
}

/// What kind of step each part of a request is taken for. For checking that what the interface offers is understood.
#[doc(hidden)]
pub fn reads_as(request: &str) -> Vec<&'static str> {
    steps::split(request).iter().map(|s| steps::parse(s).name()).collect()
}

/// The latest steps from the logs, newest first.
pub fn history(limit: usize) -> Vec<HistoryRow> {
    log::Log::new(&config::home()).read(limit)
}
