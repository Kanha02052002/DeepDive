//! The running app's named pipe. Each line is JSON: a `types::Command` one way, a `types::Event` the other.
//!
//! Besides those there are `{"hello":"openjarvis"}` to say who is calling, and `{"ask":"windows"}`, `{"ask":"look","window":1}`
//! and `{"ask":"history","limit":20}`, answered by `{"answer":...}` or `{"error":"..."}`. A `run` may also carry
//! `"keep":true` to let the job outlive the connection. Its `tag` comes back in `started`. A client is told only about its own
//! jobs, except the command line, which hears about all.
//!
//! Every client counts as another program until it says `{"ask":"person"}`, which only the command line may, recognised by
//! its program file. Only then may it answer questions or speak for the person. All of this runs as the same user, so it
//! stops programs that merely connect; it cannot stop one that drives or tampers with `deepdive.exe` or the island itself.

use crate::{
    desk::{self, Desk, Run, Seat},
    pipe::{Lines, Pipe},
    win, RUN_LIMIT,
};
use deepdive_types::{config, Command, Event, From, JobId, Snapshot, Window, WindowId};
use serde_json::{json, Value};
use std::{
    io,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering::SeqCst},
        Arc, Mutex, PoisonError, Weak,
    },
    thread,
    time::{Duration, Instant},
};

const LINE_MAX: usize = 64 * 1024;
/// A snapshot of a big window goes to the client in one line.
const ANSWER_MAX: usize = 8 * 1024 * 1024;
const CLIENTS: usize = 16;
const WRITE: Duration = Duration::from_secs(5);

fn pipe_name() -> io::Result<String> {
    // A different settings folder means a different DeepDive, which is also what keeps tests apart.
    let home = config::home().to_string_lossy().to_lowercase();
    let mark = home.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    Ok(format!(r"\\.\pipe\deepdive-{}-{mark:016x}", win::my_sid()?))
}

/// Serves until dropped.
pub struct Hub {
    stop: Arc<AtomicBool>,
    waiting: Arc<Mutex<Arc<Pipe>>>,
    clients: Arc<Mutex<Vec<Weak<Pipe>>>>,
}

/// Fails when another DeepDive, or a program pretending to be one, already has the pipe.
pub fn serve(desk: Arc<Desk>) -> io::Result<Hub> {
    let person = std::env::current_exe()?.with_file_name("deepdive.exe");
    serve_at(&pipe_name()?, desk, person)
}

fn serve_at(name: &str, desk: Arc<Desk>, person: PathBuf) -> io::Result<Hub> {
    let first = Arc::new(Pipe::listen(name, true).map_err(|e| {
        io::Error::new(e.kind(), format!("DeepDive is already running, or another program has taken its pipe ({e})"))
    })?);
    let hub = Hub { stop: Arc::default(), waiting: Arc::new(Mutex::new(first.clone())), clients: Arc::default() };
    let (stop, waiting, clients, name) = (hub.stop.clone(), hub.waiting.clone(), hub.clients.clone(), name.to_owned());
    spawn("hub", move || {
        let mut pipe = first;
        while !stop.load(SeqCst) {
            let came = pipe.accept().is_ok();
            if stop.load(SeqCst) {
                break;
            }
            // Made before this one is let go, so the name is never free for someone else to take.
            let next = loop {
                match Pipe::listen(&name, false) {
                    Ok(p) => break Arc::new(p),
                    Err(_) if stop.load(SeqCst) => return,
                    Err(_) => thread::sleep(Duration::from_millis(500)),
                }
            };
            *waiting.lock().unwrap_or_else(PoisonError::into_inner) = next.clone();
            let client = std::mem::replace(&mut pipe, next);
            // `Drop` may have closed the old one between the check above and here.
            if stop.load(SeqCst) {
                break;
            }
            let mut all = clients.lock().unwrap_or_else(PoisonError::into_inner);
            all.retain(|c| c.strong_count() > 0);
            if came && all.len() < CLIENTS {
                all.push(Arc::downgrade(&client));
                let (desk, person) = (desk.clone(), person.clone());
                let _ = spawn("hub client", move || {
                    let person = client.who().is_ok_and(|p| same_file(&p, &person));
                    attend(client, desk, person)
                });
            }
        }
    })?;
    Ok(hub)
}

fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> io::Result<()> {
    thread::Builder::new().name(name.into()).stack_size(256 * 1024).spawn(f).map(drop)
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.stop.store(true, SeqCst);
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner).close();
        for c in self.clients.lock().unwrap_or_else(PoisonError::into_inner).iter().filter_map(Weak::upgrade) {
            c.close();
        }
    }
}

fn attend(pipe: Arc<Pipe>, desk: Arc<Desk>, may_be_person: bool) {
    let out = Arc::new(Mutex::new(()));
    let write = {
        let (pipe, out) = (pipe.clone(), out.clone());
        move |v: &Value| {
            let _one = out.lock().unwrap_or_else(PoisonError::into_inner);
            // A client that does not read is let go, so it cannot hold anything up.
            pipe.write(format!("{v}\n").as_bytes(), WRITE).inspect_err(|_| pipe.close()).is_ok()
        }
    };
    let (seat, told) = desk.join();
    let (tell, ended) = (write.clone(), pipe.clone());
    let telling = spawn("hub events", move || {
        let _ = told.into_iter().all(|event| tell(&json!(event)));
        ended.close();
    });
    let mut lines = Lines::new(pipe.clone(), LINE_MAX);
    let mut who = Who { may_be_person, person: false, jarvis: false };
    while telling.is_ok() {
        let line = match lines.next(None) {
            Ok(Some(line)) => line,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                write(&json!({"error": "line too long"}));
                break;
            }
            _ => break,
        };
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Ok(asked) = serde_json::from_slice::<Value>(&line) else {
            write(&json!({"error": "not JSON"}));
            continue;
        };
        if asked["bye"] == true {
            break;
        }
        if let Err(why) = answer(&asked, &desk, &seat, &mut who, &write) {
            let mut line = json!({ "error": why });
            if let Some(tag) = asked.get("tag") {
                line["tag"] = tag.clone();
            }
            write(&line);
        }
    }
    drop(seat);
    pipe.close();
}

struct Who {
    may_be_person: bool,
    person: bool,
    jarvis: bool,
}

fn answer(asked: &Value, desk: &Desk, seat: &Seat, who: &mut Who, write: &impl Fn(&Value) -> bool) -> Result<(), String> {
    if let Some(name) = asked["hello"].as_str() {
        who.jarvis |= name.to_lowercase().contains("openjarvis");
        return Ok(());
    }
    if let Some(what) = asked["ask"].as_str() {
        let found = match what {
            "person" if who.may_be_person => {
                who.person = true;
                seat.hear_all();
                json!(true)
            }
            "person" => return Err("only the command line speaks for the person".into()),
            "windows" => json!((desk.app.windows)()?),
            "look" => json!((desk.app.look)(asked["window"].as_i64().ok_or("which window?")? as WindowId)?),
            "history" => json!((desk.app.history)(asked["limit"].as_u64().unwrap_or(20).min(200) as usize)?),
            _ => return Err("unknown question".into()),
        };
        write(&json!({ "answer": found }));
        return Ok(());
    }
    let command = <Command as serde::Deserialize>::deserialize(asked).map_err(|e| format!("not a command: {e}"))?;
    match command {
        Command::Run { request, mode, window, background, from, tag } => seat.run(Run {
            request,
            mode,
            window,
            background,
            from: if who.person { from } else { From::Program },
            tag: tag.chars().take(80).collect(),
            keep: asked["keep"].as_bool().unwrap_or(false),
            from_jarvis: who.jarvis,
        }),
        Command::Stop { .. } => {
            (desk.app.send)(command);
            Ok(())
        }
        _ if who.person => {
            (desk.app.send)(command);
            Ok(())
        }
        Command::Answer { .. } => Err("only the person can answer this, in DeepDive's own window".into()),
        Command::File { .. } | Command::App { .. } | Command::Undo { .. } | Command::Listen { .. } | Command::TryVoice | Command::TryName { .. } | Command::Reload | Command::Quit => Err("only the person can do this".into()),
    }
}

/// How a run ended. Three outcomes, plus never having begun.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Done,
    NotDone,
    /// Some of it may have happened. Never repeat it without looking first.
    Unknown(String),
    Refused(String),
}

/// A connection to the running app.
pub struct Client {
    pipe: Arc<Pipe>,
    lines: Mutex<Lines>,
}

/// `None` when DeepDive is not running, or when the pipe is not this user's.
pub fn connect() -> Option<Client> {
    connect_at(&pipe_name().ok()?).ok()
}

/// For the command line only: may also answer questions. `None` as well when the app does not accept that.
pub fn connect_person() -> Option<Client> {
    connect()?.person()
}

fn connect_at(name: &str) -> io::Result<Client> {
    let pipe = Arc::new(Pipe::connect(name)?);
    Ok(Client { lines: Mutex::new(Lines::new(pipe.clone(), ANSWER_MAX)), pipe })
}

impl Client {
    fn write(&self, line: &Value) -> Result<(), String> {
        self.pipe.write(format!("{line}\n").as_bytes(), WRITE).map_err(|_| GONE.into())
    }

    /// Says which program is calling. The app must not ask OpenJarvis for help with work that OpenJarvis asked for.
    pub fn hello(&self, who: &str) -> Result<(), String> {
        self.write(&json!({ "hello": who }))
    }

    fn person(self) -> Option<Self> {
        self.ask::<bool>(json!({"ask": "person"})).ok().map(|_| self)
    }

    pub fn send(&self, command: &Command) -> Result<(), String> {
        self.write(&json!(command))
    }

    /// Ends whatever is being waited for, from any thread. The app stops what this client asked for.
    pub fn close(&self) {
        // The app sees the pipe itself end only when this client is dropped, which may be later.
        let _ = self.pipe.write(b"{\"bye\":true}\n", Duration::from_secs(1));
        self.pipe.close();
    }

    fn line(&self, until: Instant) -> io::Result<Value> {
        let left = until.saturating_duration_since(Instant::now());
        let line = self.lines.lock().unwrap_or_else(PoisonError::into_inner).next(Some(left))?;
        let line = line.ok_or(io::ErrorKind::UnexpectedEof)?;
        serde_json::from_slice(&line).map_err(io::Error::other)
    }

    fn ask<T: serde::de::DeserializeOwned>(&self, question: Value) -> Result<T, String> {
        self.write(&question)?;
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            let mut line = self.line(until).map_err(|_| "DeepDive did not answer in time")?;
            if let Some(why) = line["error"].as_str() {
                return Err(why.into());
            }
            // Events of other jobs may come in between.
            if let Some(found) = line.get_mut("answer") {
                return serde_json::from_value(found.take()).map_err(|_| "DeepDive gave an answer that makes no sense".into());
            }
        }
    }

    pub fn windows(&self) -> Result<Vec<Window>, String> {
        self.ask(json!({"ask": "windows"}))
    }

    pub fn look(&self, window: WindowId) -> Result<Snapshot, String> {
        self.ask(json!({"ask": "look", "window": window}))
    }

    pub fn history(&self, limit: usize) -> Result<Vec<Value>, String> {
        self.ask(json!({"ask": "history", "limit": limit}))
    }

    /// The next event: of this client's own jobs, or of every job for the command line. `None` when nothing came in time.
    pub fn next(&self, limit: Duration) -> Result<Option<Event>, String> {
        let until = Instant::now() + limit;
        loop {
            match self.line(until) {
                Ok(line) if line["error"].is_string() => return Err(line["error"].as_str().unwrap_or_default().into()),
                Ok(line) => {
                    if let Ok(event) = serde_json::from_value(line) {
                        return Ok(Some(event));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::TimedOut => return Ok(None),
                Err(_) => return Err(GONE.into()),
            }
        }
    }

    /// Runs `command` to its end, handing over each event of that job.
    pub fn run(&self, command: &Command, each: &mut dyn FnMut(&Event)) -> Outcome {
        self.run_for(command, RUN_LIMIT, each)
    }

    pub(crate) fn run_for(&self, command: &Command, limit: Duration, each: &mut dyn FnMut(&Event)) -> Outcome {
        let mine = win::secret().unwrap_or_default();
        let mut line = json!(command);
        line["tag"] = mine.as_str().into();
        if let Err(why) = self.write(&line) {
            return Outcome::Refused(why);
        }
        let until = Instant::now() + limit;
        let mut job: Option<JobId> = None;
        loop {
            let line = match self.line(until) {
                Ok(line) => line,
                Err(e) => {
                    // Closing makes the app stop the job, even one that is still waiting its turn.
                    self.close();
                    let why = match e.kind() {
                        io::ErrorKind::TimedOut => "it took too long and was told to stop",
                        _ => "the connection to DeepDive ended",
                    };
                    return Outcome::Unknown(match job {
                        Some(_) => why.into(),
                        None => format!("{why}; it had not started as far as is known"),
                    });
                }
            };
            if let (Some(why), true) = (line["error"].as_str(), line["tag"] == mine.as_str()) {
                return Outcome::Refused(why.into());
            }
            let Ok(event) = serde_json::from_value::<Event>(line) else { continue };
            match &event {
                Event::Started { job: j, tag, .. } if *tag == mine => job = Some(*j),
                e if job.is_none() || desk::job(e) != job => continue,
                _ => {}
            }
            each(&event);
            if let Event::Finished { ok, .. } = event {
                return if ok { Outcome::Done } else { Outcome::NotDone };
            }
        }
    }
}

const GONE: &str = "the connection to DeepDive ended";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fake, jarvis::tests::turn, text};
    use deepdive_types::Mode;
    use std::sync::atomic::AtomicU32;

    fn name() -> String {
        static N: AtomicU32 = AtomicU32::new(0);
        format!(r"\\.\pipe\deepdive-test-{}-{}", std::process::id(), N.fetch_add(1, SeqCst))
    }
    /// `person`: this test program counts as the command line.
    fn start(person: bool) -> (String, fake::Fake, Hub) {
        let (name, fake) = (name(), fake::start());
        let exe = if person { std::env::current_exe().unwrap() } else { r"C:\nowhere\deepdive.exe".into() };
        let hub = serve_at(&name, fake.desk.clone(), exe).unwrap();
        (name, fake, hub)
    }
    fn run(request: &str, from: From) -> Command {
        Command::Run { request: request.into(), mode: Mode::Live, window: None, background: true, from, tag: String::new() }
    }
    fn raw(c: &Client, line: &str) {
        c.pipe.write(line.as_bytes(), WRITE).unwrap();
    }
    fn reply(c: &Client) -> io::Result<Value> {
        c.line(Instant::now() + Duration::from_secs(5))
    }

    #[test]
    fn windows_look_history_and_a_run() {
        let (name, fake, _hub) = start(false);
        let c = connect_at(&name).unwrap();
        assert_eq!(c.windows().unwrap().len(), 3);
        assert_eq!(c.look(1).unwrap().elements.len(), 3);
        assert_eq!(c.look(2), Err("this app is blocked".into()));
        assert_eq!(c.history(2).unwrap().len(), 2);
        let mut seen = vec![];
        assert_eq!(c.run(&run("click Save", From::Person), &mut |e| seen.push(e.clone())), Outcome::Done);
        assert!(matches!(seen[0], Event::Started { .. }) && matches!(seen.last(), Some(Event::Finished { .. })));
        assert_eq!(c.run(&run("no screen", From::Program), &mut |_| {}), Outcome::NotDone);
        // Whatever it wrote, it is a program.
        assert!(fake.saw(|c| matches!(c, Command::Run { from: From::Program, .. })));
        assert!(!fake.got.lock().unwrap().iter().any(|c| matches!(c, Command::Run { from: From::Person, .. })));
    }

    #[test]
    fn a_program_cannot_answer_or_listen_or_quit() {
        let (name, fake, _hub) = start(false);
        let c = connect_at(&name).unwrap();
        for bad in [r#"{"ask":"person"}"#, r#"{"do":"answer","ask":77,"yes":true}"#, r#"{"do":"listen","on":true}"#, r#"{"do":"listen","on":false}"#, r#"{"do":"undo","count":1}"#, r#"{"do":"reload"}"#, r#"{"do":"quit"}"#] {
            raw(&c, &format!("{bad}\n"));
            assert!(reply(&c).unwrap()["error"].is_string(), "{bad}");
        }
        assert!(connect_at(&name).unwrap().person().is_none());
        assert_eq!(connect_at(&name).unwrap().history(5).unwrap().len(), 3, "reading what happened is fine");
        assert!(fake.got.lock().unwrap().is_empty());
        c.send(&Command::Stop { job: None }).unwrap();
        assert!(fake.saw(|c| matches!(c, Command::Stop { job: None })));
    }

    #[test]
    fn the_command_line_can_answer() {
        let (name, fake, _hub) = start(true);
        // Even from the right program it must be claimed first.
        let c = connect_at(&name).unwrap();
        raw(&c, "{\"do\":\"answer\",\"ask\":77,\"yes\":true}\n");
        assert!(reply(&c).unwrap()["error"].is_string());
        let c = c.person().unwrap();
        let end = c.run(&run("ask me", From::Person), &mut |e| {
            if let Event::Ask { ask, .. } = e {
                c.send(&Command::Answer { ask: *ask, yes: true }).unwrap();
            }
        });
        assert_eq!(end, Outcome::Done);
        c.send(&Command::Undo { count: 1 }).unwrap();
        assert!(fake.saw(|c| matches!(c, Command::Undo { count: 1 })));
        assert!(fake.saw(|c| matches!(c, Command::Run { from: From::Person, .. })));
    }

    #[test]
    fn two_clients_keep_their_own_runs() {
        let (name, _fake, _hub) = start(false);
        let (a, b) = (connect_at(&name).unwrap(), connect_at(&name).unwrap());
        // The same words and the same tag of their own on purpose: each still gets exactly one job.
        let same = json!({"do": "run", "request": "late click Save", "mode": "live", "window": null, "background": true, "tag": "x"});
        for c in [&a, &b] {
            raw(c, &format!("{same}\n"));
        }
        for c in [&a, &b] {
            let mut tags = vec![];
            while let Some(e) = c.next(Duration::from_secs(1)).unwrap() {
                if let Event::Started { tag, .. } = e {
                    tags.push(tag);
                }
            }
            assert_eq!(tags, ["x"], "only the own one is told");
        }
        let go = |c: &Client| {
            let mut jobs = vec![];
            let end = c.run(&run("late click Save", From::Program), &mut |e| if let Event::Started { job, .. } = e { jobs.push(*job) });
            assert_eq!(end, Outcome::Done);
            assert_eq!(jobs.len(), 1);
            jobs[0]
        };
        thread::scope(|s| {
            let (x, y) = (s.spawn(|| go(&a)), s.spawn(|| go(&b)));
            assert_ne!(x.join().unwrap(), y.join().unwrap());
        });
    }

    #[test]
    fn private_events_stay_in_the_app() {
        let (name, _fake, _hub) = start(true);
        let (a, person, program) = (connect_at(&name).unwrap(), connect_at(&name).unwrap().person().unwrap(), connect_at(&name).unwrap());
        program.windows().unwrap();
        a.run(&run("click Save", From::Program), &mut |_| {});
        let mut all = vec![];
        while let Some(e) = person.next(Duration::from_millis(500)).unwrap() {
            all.push(e);
        }
        assert!(all.iter().any(|e| matches!(e, Event::Finished { .. })), "the command line can follow others");
        assert!(all.iter().all(|e| !matches!(e, Event::Started { tag, .. } if !tag.is_empty())));
        assert!(!format!("{all:?}").contains("PRIVATE"));
        assert_eq!(program.next(Duration::from_millis(300)), Ok(None), "another program hears nothing of it");
    }

    #[test]
    fn bad_lines() {
        let (name, fake, _hub) = start(false);
        let c = connect_at(&name).unwrap();
        for bad in ["nonsense", "[1,2]", "7", "{}", r#"{"do":"fly"}"#, r#"{"do":"run"}"#, r#"{"ask":"secrets"}"#, r#"{"ask":"look"}"#, "\u{0}"] {
            raw(&c, &format!("{bad}\n"));
            assert!(reply(&c).unwrap()["error"].is_string(), "{bad:?}");
        }
        c.pipe.write(b"\xff\xfe{\n", WRITE).unwrap();
        assert!(reply(&c).unwrap()["error"].is_string());
        raw(&c, r#"{"do":"run","request":" ","mode":"live","window":null,"background":true,"tag":"five"}"#);
        raw(&c, "\n");
        assert_eq!(reply(&c).unwrap()["tag"], "five");
        assert_eq!(c.windows().unwrap().len(), 3, "still works after all that");
        let _ = c.pipe.write(&vec![b'x'; 300_000], WRITE);
        let mut last = Value::Null;
        while let Ok(v) = reply(&c) {
            last = v;
        }
        assert_eq!(last["error"], "line too long");
        assert_eq!(connect_at(&name).unwrap().windows().unwrap().len(), 3, "others are not affected");
        assert!(fake.got.lock().unwrap().is_empty());
    }

    #[test]
    fn leaving_stops_the_job_unless_told_to_keep() {
        let (name, fake, _hub) = start(false);
        let c = connect_at(&name).unwrap();
        raw(&c, "{\"do\":\"run\",\"request\":\"slow\",\"mode\":\"live\",\"window\":null,\"background\":true,\"keep\":true}\n");
        assert!(matches!(c.next(Duration::from_secs(5)).unwrap(), Some(Event::Started { job: 1, .. })));
        drop(c);
        let c = connect_at(&name).unwrap();
        let end = c.run_for(&run("slow", From::Program), Duration::from_millis(300), &mut |_| {});
        assert!(matches!(end, Outcome::Unknown(_)));
        assert!(fake.saw(|c| matches!(c, Command::Stop { job: Some(2) })));
        // One that starts only after its client has gone is stopped too.
        let c = connect_at(&name).unwrap();
        c.run_for(&run("late slow", From::Program), Duration::from_millis(100), &mut |_| {});
        assert!(fake.saw(|c| matches!(c, Command::Stop { job: Some(3) })));
        assert!(!fake.got.lock().unwrap().iter().any(|c| matches!(c, Command::Stop { job: Some(1) })));
    }

    #[test]
    fn a_client_that_does_not_read_is_let_go() {
        let (name, _fake, _hub) = start(false);
        let (lazy, other) = (connect_at(&name).unwrap(), connect_at(&name).unwrap());
        lazy.send(&run("flood", From::Program)).unwrap();
        thread::sleep(Duration::from_millis(300));
        assert_eq!(other.windows().map(|w| w.len()).or_else(|_| connect_at(&name).unwrap().windows().map(|w| w.len())), Ok(3));
        let until = Instant::now() + Duration::from_secs(10);
        while lazy.line(until).is_ok() {}
        assert!(Instant::now() < until, "it should have been cut off");
    }

    #[test]
    fn the_name_cannot_be_taken_twice() {
        let (name, fake, hub) = start(false);
        assert!(serve_at(&name, fake.desk.clone(), "x".into()).is_err());
        assert!(Pipe::listen(&name, true).is_err());
        let c = connect_at(&name).unwrap();
        assert!(c.windows().is_ok());
        drop(hub);
        assert!(reply(&c).is_err(), "clients are let go with the hub");
        thread::sleep(Duration::from_millis(200));
        assert!(connect_at(&name).is_err());
        let _again = serve_at(&name, fake.desk.clone(), "x".into()).unwrap();
    }

    #[test]
    fn only_this_user_and_not_over_the_network() {
        use windows::Win32::{
            Foundation::LocalFree,
            Foundation::HLOCAL,
            Security::{Authorization::*, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR},
        };
        let (name, _fake, _hub) = start(false);
        let c = connect_at(&name).unwrap();
        let sid = win::my_sid().unwrap();
        let text = unsafe {
            let (mut all, mut text) = (PSECURITY_DESCRIPTOR::default(), windows::core::PWSTR::null());
            let what = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
            GetSecurityInfo(c.pipe.raw(), SE_KERNEL_OBJECT, what, None, None, None, None, Some(&mut all)).ok().unwrap();
            ConvertSecurityDescriptorToStringSecurityDescriptorW(all, SDDL_REVISION_1, what, &mut text, None).unwrap();
            let out = text.to_string().unwrap();
            let _ = (LocalFree(HLOCAL(text.0.cast())), LocalFree(HLOCAL(all.0)));
            out
        };
        println!("pipe permissions: {text}");
        assert!(text.starts_with(&format!("O:{sid}D:P(A;;")) && text.matches("(").count() == 1 && text.ends_with(&format!(";;;{sid})")), "{text}");
        // The same without the refusal, to know that the path itself works on this computer.
        let open = format!("{name}-open");
        let _open = unsafe {
            use windows::Win32::{Storage::FileSystem::PIPE_ACCESS_DUPLEX, System::Pipes::*};
            win::Owned(CreateNamedPipeW(&windows::core::HSTRING::from(&open), PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 1, 64, 64, 0, None))
        };
        let reached = std::fs::OpenOptions::new().read(true).open(open.replace(r"\\.\", r"\\127.0.0.1\"));
        println!("a pipe without the refusal over the network path: {:?}", reached.map(drop));
        let far = name.replace(r"\\.\", r"\\127.0.0.1\");
        let refused = Pipe::connect(&far).err().map(|e| e.to_string());
        println!("over the network path: {refused:?}");
        assert!(refused.is_some());
    }

    #[test]
    fn work_from_openjarvis_blocks_asking_openjarvis() {
        let _turn = turn();
        let (name, _fake, _hub) = start(false);
        let (jarvis, other) = (connect_at(&name).unwrap(), connect_at(&name).unwrap());
        other.hello("claude").unwrap();
        jarvis.hello("OpenJarvis").unwrap();
        let ask = || crate::jarvis::open("http://127.0.0.1:9", "", false).choose("a", "b", &["c".into()]).unwrap_err().to_string();
        other.run(&run("click Save", From::Program), &mut |_| assert!(!ask().contains("itself")));
        let mut during = vec![];
        jarvis.run(&run("ask", From::Program), &mut |e| {
            if let Event::Ask { .. } = e {
                during.push(ask());
                other.send(&Command::Stop { job: None }).unwrap();
            }
        });
        assert!(during.len() == 1 && during[0].contains("itself"), "{during:?}");
        assert!(!ask().contains("itself"), "over when the job is over");
    }

    #[test]
    fn choosing_a_window() {
        let all = || vec![fake::window(1, "Notes"), fake::window(2, "Notes - old"), fake::window(3, "My letter")];
        assert_eq!(text::pick(all(), "notes").unwrap().id, 1);
        assert_eq!(text::pick(all(), "LETTER").unwrap().id, 3);
        assert!(text::pick(all(), "note").unwrap_err().contains("2 windows"));
        assert!(text::pick(all(), " ").is_err() && text::pick(all(), "x").is_err());
    }
}
