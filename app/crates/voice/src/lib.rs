//! Speech in and talk-back, offline, with what comes with Windows.
//!
//! The engines live in a helper process of the same program. It starts when first needed, stays for about two minutes
//! after the last use, and dies with this process. This side holds only a pipe and two small threads.
//!
//! What was heard is a request, never an answer: `Event::Heard` must not be turned into `Command::Answer`,
//! because a recording or another person could say "yes".

mod ear;
mod guess;
mod helper;
mod kitten;
mod mouth;
mod ort;
mod player;
mod say;
mod stream;
mod words;

use deepdive_types::{config, Event, State, Tone};
use helper::{Order, Setup};
use std::{
    io::{BufRead, BufReader, Write},
    os::windows::{io::{AsRawHandle, FromRawHandle, OwnedHandle}, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering::SeqCst},
        mpsc::{channel, Receiver, RecvTimeoutError, Sender},
        Arc,
    },
    thread::{Builder, JoinHandle},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HANDLE,
    System::{
        JobObjects::*,
        Threading::{WaitForSingleObject, CREATE_NO_WINDOW},
    },
};

#[doc(hidden)]
pub use helper::Out;
pub use words::Sentences;

/// How long the helper stays warm.
const WARM: Duration = Duration::from_secs(120);

type Emit = Arc<dyn Fn(Event) + Send + Sync>;

/// Body of the helper process. The program must call this, and nothing else, when its first argument is "voice-helper".
pub fn helper() -> i32 {
    helper::run()
}

/// Changes for tests. With this in use the microphone and the speakers are never opened.
#[doc(hidden)]
pub struct Rig {
    pub out: Out,
    pub warm: Duration,
}

pub struct Voice {
    tx: Sender<Do>,
    talk_back: bool,
    speaker: String,
    /// Process id of the helper, or 0.
    helper: Arc<AtomicU32>,
    /// The helper is in a job that ends with this process.
    tied: Arc<AtomicBool>,
    boss: Option<JoinHandle<()>>,
}

enum Do {
    Order(Order),
    /// The helper with this number closed its end.
    Gone(u32),
    Quit,
}

impl Voice {
    pub fn new(config: &config::Voice, emit: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Self::with(config, Arc::new(emit), None)
    }

    #[doc(hidden)]
    pub fn rigged(config: &config::Voice, emit: impl Fn(Event) + Send + Sync + 'static, rig: Rig) -> Self {
        Self::with(config, Arc::new(emit), Some(rig))
    }

    fn with(config: &config::Voice, emit: Emit, rig: Option<Rig>) -> Self {
        let (tx, rx) = channel();
        let (helper, tied) = (Arc::<AtomicU32>::default(), Arc::<AtomicBool>::default());
        let boss = Boss {
            setup: Setup {
                language: config.language.clone(),
                rate: config.rate,
                speaker: config.speaker.clone(),
                devices: rig.is_none(),
                out: rig.as_ref().map_or(Out::Speakers, |r| r.out.clone()),
            },
            warm: rig.map_or(WARM, |r| r.warm),
            emit,
            back: tx.clone(),
            pid: helper.clone(),
            tied: tied.clone(),
            names: None,
            live: None,
            count: 0,
        };
        let boss = Builder::new().name("voice".into()).stack_size(128 << 10).spawn(move || boss.run(rx)).ok();
        Self { tx, talk_back: config.talk_back, speaker: config.speaker.clone(), helper, tied, boss }
    }

    fn order(&self, o: Order) {
        let _ = self.tx.send(Do::Order(o));
    }

    /// What is on screen and which apps there are, so that short commands are heard well. Cheap: it never starts the
    /// helper. It may come after `listen(true)`: what was said so far is then heard again, knowing the names.
    pub fn prepare(&self, names: &[String], apps: &[String]) {
        self.order(Order::Names { names: words::sayable(names), apps: words::sayable(apps) });
    }

    /// True when the talk key goes down, false when it comes up. Stops any talking first.
    /// After the release comes `State::Ready`, then `Heard`, or a problem `Note` with job 0.
    pub fn listen(&self, on: bool) {
        self.order(if on { Order::Listen { wav: None } } else { Order::Release });
    }

    /// `listen(true)` with a sound file (16 kHz, 16 bit, one channel) in place of the microphone.
    #[doc(hidden)]
    pub fn listen_to(&self, wav: &Path) {
        self.order(Order::Listen { wav: Some(PathBuf::from(wav)) });
    }

    /// Reads whole sentences aloud, after any that are still waiting. For an answer that arrives in pieces, pass the pieces
    /// through `Sentences`. Does nothing when talk-back is off in the settings or while the person is talking.
    pub fn speak(&self, text: &str, tone: Tone) {
        let text = words::plain(text);
        if self.talk_back && text.chars().any(char::is_alphanumeric) {
            self.order(Order::Say { text, tone });
        }
    }

    /// Call when there will soon be something to say. Loading a KittenTTS voice takes a second, which passes unnoticed then.
    pub fn warm_up(&self) {
        if self.talk_back && self.speaker != "windows" && has_kitten() {
            self.order(Order::Warm);
        }
    }

    /// Lets the person hear the chosen voice, also when talk-back is off.
    pub fn sample(&self) {
        let say = |text: &str, tone| self.order(Order::Say { text: text.into(), tone });
        self.hush();
        let name = kitten::cast(&self.speaker, Tone::Plain).0;
        if self.speaker == "moods" && has_kitten() {
            say("This is how I answer you.", Tone::Plain);
            say("Shall I go ahead?", Tone::Asking);
            say("I could not find that button.", Tone::Sorry);
            say("All done!", Tone::Glad);
        } else if self.speaker == name && has_kitten() {
            say(&format!("Hello, I am {}{}. This is how I sound.", name[..1].to_uppercase(), &name[1..]), Tone::Plain);
        } else {
            say("Hello. This is how I sound.", Tone::Plain);
        }
    }

    /// Stops talking and forgets what was still to be said.
    pub fn hush(&self) {
        self.order(Order::Hush);
    }

    #[doc(hidden)]
    pub fn helper_pid(&self) -> u32 {
        self.helper.load(SeqCst)
    }
    #[doc(hidden)]
    pub fn helper_is_tied(&self) -> bool {
        self.tied.load(SeqCst)
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        let _ = self.tx.send(Do::Quit);
        if let Some(b) = self.boss.take() {
            let _ = b.join();
        }
    }
}

/// The KittenTTS voices are on this computer.
pub fn has_kitten() -> bool {
    kitten::folder().is_some()
}

/// The same with a KittenTTS voice, as 16-bit samples, 24000 a second; for tests and for choosing who gets which mood.
#[doc(hidden)]
pub fn kitten_says(lines: &[(&str, &str, f32)]) -> Result<Vec<Vec<u8>>, String> {
    let k = kitten::Kitten::open(&kitten::folder().ok_or("the voices are not here")?)?;
    lines.iter().map(|(who, text, pace)| Ok(k.sound(text, who, *pace)?.unwrap_or_default())).collect()
}

/// Speech into a WAV file, for tests.
#[doc(hidden)]
pub fn speak_to_file(text: &str, file: &Path) -> Result<(), String> {
    mouth::to_file(text, file)
}

/// Runs on its own thread and is the only one that starts, feeds and stops the helper, so nothing can cross.
struct Boss {
    setup: Setup,
    warm: Duration,
    emit: Emit,
    back: Sender<Do>,
    pid: Arc<AtomicU32>,
    tied: Arc<AtomicBool>,
    /// Kept to tell every new helper.
    names: Option<Order>,
    live: Option<Live>,
    count: u32,
}

struct Live {
    child: Child,
    number: u32,
    /// Listening or speaking, by its own account.
    busy: Arc<AtomicBool>,
    /// Asked to listen or speak, and no word from it since.
    asked: Arc<AtomicBool>,
    /// When it was last needed. New names do not count, or every change of window would keep it here.
    used: Instant,
    /// Closing this ends the helper even if this process is killed.
    _job: Option<OwnedHandle>,
}

fn job_for(child: &Child) -> windows_core::Result<OwnedHandle> {
    unsafe {
        let job = OwnedHandle::from_raw_handle(CreateJobObjectW(None, None)?.0);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(HANDLE(job.as_raw_handle()), JobObjectExtendedLimitInformation, &limits as *const _ as _, size_of_val(&limits) as u32)?;
        AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(child.as_raw_handle()))?;
        Ok(job)
    }
}

fn write(child: &mut Child, order: &Order) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(order)?;
    line.push(b'\n');
    child.stdin.as_mut().ok_or(std::io::ErrorKind::BrokenPipe)?.write_all(&line)
}

impl Boss {
    fn run(mut self, rx: Receiver<Do>) {
        loop {
            let next = match &self.live {
                Some(l) => rx.recv_timeout(self.warm.saturating_sub(l.used.elapsed())),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match next {
                Ok(Do::Order(order)) => self.pass_on(order),
                Ok(Do::Gone(n)) if self.live.as_ref().is_some_and(|l| l.number == n) => self.lost(),
                Ok(Do::Gone(_)) => {}
                Err(RecvTimeoutError::Timeout) => match &mut self.live {
                    Some(l) if l.busy.load(SeqCst) => l.used = Instant::now(),
                    _ => self.stop(),
                },
                Ok(Do::Quit) | Err(RecvTimeoutError::Disconnected) => return self.stop(),
            }
        }
    }

    fn pass_on(&mut self, order: Order) {
        let starts = matches!(order, Order::Listen { .. } | Order::Say { .. });
        if self.live.is_none() && (starts || matches!(order, Order::Warm)) {
            if let Err(why) = self.start() {
                return self.trouble(format!("DeepDive's speech helper could not start: {why}"));
            }
        }
        if let Some(live) = &mut self.live {
            if !matches!(order, Order::Names { .. }) {
                live.used = Instant::now();
            }
            if starts || matches!(order, Order::Hush) {
                live.asked.store(starts, SeqCst);
            }
            if write(&mut live.child, &order).is_err() {
                self.lost();
            }
        }
        if matches!(order, Order::Names { .. }) {
            self.names = Some(order);
        }
    }

    fn start(&mut self) -> std::io::Result<()> {
        let mut child = Command::new(std::env::current_exe()?)
            .arg("voice-helper")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()?;
        self.count += 1;
        let (number, job) = (self.count, job_for(&child).ok());
        let (busy, asked) = (Arc::<AtomicBool>::default(), Arc::<AtomicBool>::default());
        let (emit, back, b, a) = (self.emit.clone(), self.back.clone(), busy.clone(), asked.clone());
        let out = child.stdout.take();
        // Without a job it still leaves on its own once its input closes, so this is not worth refusing to work for.
        self.tied.store(job.is_some(), SeqCst);
        self.pid.store(child.id(), SeqCst);
        self.live = Some(Live { child, number, busy, asked, used: Instant::now(), _job: job });
        Builder::new().name("voice events".into()).stack_size(128 << 10).spawn(move || {
            for line in out.into_iter().flat_map(|o| BufReader::new(o).lines()).map_while(Result::ok) {
                let Ok(event) = serde_json::from_str::<Event>(&line) else { continue };
                if let Event::State { state } = event {
                    a.store(false, SeqCst);
                    b.store(state != State::Ready, SeqCst);
                }
                emit(event);
            }
            let _ = back.send(Do::Gone(number));
        })?;
        let live = self.live.as_mut().unwrap();
        write(&mut live.child, &Order::Setup(self.setup.clone()))?;
        self.names.as_ref().map_or(Ok(()), |n| write(&mut live.child, n))
    }

    /// It ended by itself. The next request starts a new one; what was being said is not guessed at.
    fn lost(&mut self) {
        let cut_off = self.live.as_ref().is_some_and(|l| l.busy.load(SeqCst) || l.asked.load(SeqCst));
        self.stop();
        if cut_off {
            self.trouble("DeepDive's speech helper stopped unexpectedly. Please try again.".into());
        }
    }

    fn trouble(&self, text: String) {
        (self.emit)(Event::Note { job: 0, text, problem: true });
        (self.emit)(Event::State { state: State::Ready });
    }

    fn stop(&mut self) {
        let Some(mut live) = self.live.take() else { return };
        drop(live.child.stdin.take());
        if unsafe { WaitForSingleObject(HANDLE(live.child.as_raw_handle()), 1000) }.0 != 0 {
            let _ = live.child.kill();
        }
        let _ = live.child.wait();
        self.pid.store(0, SeqCst);
    }
}
