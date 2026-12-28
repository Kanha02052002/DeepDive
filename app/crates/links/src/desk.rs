//! Keeps track of which program asked for which job, for the hub and the HTTP API together.

use crate::{
    jarvis::{self, Serving},
    win,
};
use deepdive_types::{Command, Event, From, JobId, Mode, Snapshot, Window, WindowId};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{
        mpsc::{sync_channel, Receiver, SyncSender},
        Arc, Mutex, MutexGuard, PoisonError, Weak,
    },
    time::{Duration, Instant},
};

/// What the running app offers. Each may be called from any thread, so `windows` and `look` open their own screen.
#[derive(Clone)]
pub struct App {
    /// `brain::Handle::send`. Must not wait for the job.
    pub send: Arc<dyn Fn(Command) + Send + Sync>,
    /// Must leave out blocked apps and DeepDive's own windows.
    pub windows: Arc<dyn Fn() -> Result<Vec<Window>, String> + Send + Sync>,
    /// Must refuse blocked apps.
    pub look: Arc<dyn Fn(WindowId) -> Result<Snapshot, String> + Send + Sync>,
    /// Newest first.
    pub history: Arc<dyn Fn(usize) -> Result<Vec<Value>, String> + Send + Sync>,
}

/// Where the app posts every event: `emit` calls `post`.
#[derive(Clone)]
pub struct Bus(Weak<Desk>);

impl Bus {
    /// Never blocks: a client that does not keep up is dropped.
    pub fn post(&self, event: &Event) {
        if let Some(desk) = self.0.upgrade() {
            desk.post(event);
        }
    }
}

struct Owner {
    seat: u64,
    /// The client's own, given back to it in `Started`.
    tag: String,
    keep: bool,
    gone: bool,
    /// Held while OpenJarvis is waiting for this job.
    _serving: Option<Serving>,
}

struct Pending {
    since: Instant,
    owner: Owner,
}

#[derive(Default)]
struct Book {
    seats: Vec<(u64, bool, SyncSender<Event>)>,
    /// By the random tag sent to the app. Clients' own tags could be the same by chance or on purpose.
    pending: HashMap<String, Pending>,
    jobs: HashMap<JobId, Owner>,
    last: u64,
}

pub struct Desk {
    pub(crate) app: App,
    book: Mutex<Book>,
}

pub(crate) struct Run {
    pub request: String,
    pub mode: Mode,
    pub window: Option<WindowId>,
    pub background: bool,
    pub from: From,
    pub tag: String,
    /// Lets the job go on after the client has left.
    pub keep: bool,
    pub from_jarvis: bool,
}

pub(crate) fn job(e: &Event) -> Option<JobId> {
    match e {
        Event::Started { job, .. }
        | Event::Step { job, .. }
        | Event::Ahead { job, .. }
        | Event::Chose { job, .. }
        | Event::Point { job, .. }
        | Event::Note { job, .. }
        | Event::Ask { job, .. }
        | Event::Reply { job, .. }
        | Event::Finished { job, .. } => Some(*job),
        Event::State { .. } | Event::Following { .. } | Event::Heard { .. } | Event::Hearing { .. } | Event::NameHeard { .. } | Event::Woken | Event::Loudness { .. } => None,
    }
}

impl Desk {
    pub fn new(app: App) -> Arc<Self> {
        Arc::new(Self { app, book: Mutex::default() })
    }

    pub fn bus(self: &Arc<Self>) -> Bus {
        Bus(Arc::downgrade(self))
    }

    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn post(&self, event: &Event) {
        // What the person says and which window they are in is nobody else's business.
        if matches!(event, Event::Following { .. } | Event::Heard { .. } | Event::Hearing { .. } | Event::NameHeard { .. } | Event::Woken | Event::Loudness { .. }) {
            return;
        }
        let mut stop = None;
        {
            let mut book = self.book();
            if let Event::Started { job, tag, .. } = event {
                if let Some(p) = book.pending.remove(tag) {
                    if p.owner.gone {
                        stop = Some(*job);
                    }
                    book.jobs.insert(*job, p.owner);
                }
            }
            let owner = job(event).and_then(|j| book.jobs.get(&j)).map(|o| (o.seat, o.tag.clone()));
            book.seats.retain(|(id, all, tx)| {
                let own = owner.as_ref().filter(|(seat, _)| seat == id).map(|(_, tag)| tag);
                let mut event = event.clone();
                if let Event::Started { tag, .. } = &mut event {
                    *tag = own.cloned().unwrap_or_default();
                }
                (own.is_none() && !all) || tx.try_send(event).is_ok()
            });
            if let Event::Finished { job, .. } = event {
                book.jobs.remove(job);
            }
        }
        if stop.is_some() {
            (self.app.send)(Command::Stop { job: stop });
        }
    }

    /// Hears only about the jobs it asks for itself.
    pub(crate) fn join(self: &Arc<Self>) -> (Seat, Receiver<Event>) {
        // Enough for a burst; a client this far behind is not reading.
        let (tx, rx) = sync_channel(256);
        let mut book = self.book();
        book.last += 1;
        let id = book.last;
        book.seats.push((id, false, tx));
        (Seat { desk: self.clone(), id }, rx)
    }
}

/// One client. Leaving stops what it asked for, unless it said to keep going.
pub(crate) struct Seat {
    desk: Arc<Desk>,
    id: u64,
}

impl Seat {
    /// For the person: also what the island and other programs are doing.
    pub fn hear_all(&self) {
        self.desk.book().seats.iter_mut().filter(|s| s.0 == self.id).for_each(|s| s.1 = true);
    }

    pub fn run(&self, run: Run) -> Result<(), String> {
        if run.request.trim().is_empty() {
            return Err("say what to do".into());
        }
        if run.request.len() > crate::REQUEST_MAX {
            return Err("the request is too long".into());
        }
        let serving = match run.from_jarvis {
            true => Some(jarvis::serve().ok_or(
                "DeepDive is waiting for an answer from OpenJarvis right now, so it cannot take work from it. Answer first.",
            )?),
            false => None,
        };
        let tag = win::secret().map_err(|e| e.to_string())?;
        {
            let mut book = self.desk.book();
            // One whose client left and that never started would otherwise stay for ever.
            book.pending.retain(|_, p| !p.owner.gone || p.since.elapsed() < Duration::from_secs(1800));
            if book.pending.len() + book.jobs.len() >= 32 {
                return Err("too much is waiting already".into());
            }
            let owner = Owner { seat: self.id, tag: run.tag, keep: run.keep, gone: false, _serving: serving };
            book.pending.insert(tag.clone(), Pending { since: Instant::now(), owner });
        }
        (self.desk.app.send)(Command::Run {
            request: run.request,
            mode: run.mode,
            window: run.window,
            background: run.background,
            from: run.from,
            tag,
        });
        Ok(())
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        let mut stop = vec![];
        {
            let mut book = self.desk.book();
            book.seats.retain(|s| s.0 != self.id);
            for p in book.pending.values_mut().filter(|p| p.owner.seat == self.id && !p.owner.keep) {
                p.owner.gone = true;
            }
            stop.extend(book.jobs.iter().filter(|(_, o)| o.seat == self.id && !o.keep).map(|(job, _)| *job));
        }
        for job in stop {
            (self.desk.app.send)(Command::Stop { job: Some(job) });
        }
    }
}
