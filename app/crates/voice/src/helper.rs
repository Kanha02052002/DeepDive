//! The helper process: `deepdive-app.exe voice-helper`. It holds the speech engines, which need tens of megabytes,
//! and leaves when its input closes. One JSON order per line comes in, one JSON event per line goes out.

use crate::{
    ear::{find, Board, Ear, Names},
    live,
    mic::Mic,
    mouth,
    stream::{Sound, BYTES_PER_SECOND, SLICE},
    wake,
    whisper::{self, Whisper},
    words::{after_any, written},
};
use deepdive_types::{trace, Event, State, Tone};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fmt::Display,
    io::{BufRead, Write},
    path::{Path, PathBuf},
    sync::{
        mpsc::{channel, Sender},
        Arc, Condvar, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

/// Notes from here belong to no job.
const NO_JOB: u32 = 0;
/// The microphone closes by itself after this long, even if the key is still held.
const LONGEST: usize = 60 * BYTES_PER_SECOND as usize;
/// People let go while the last sound is still in the air, so this many more slices are kept.
const TAIL: u32 = 2;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Out {
    Speakers,
    /// Tests only: see `player::Pretend`.
    Pretend { log: PathBuf },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Setup {
    pub language: String,
    pub rate: i32,
    pub speaker: String,
    /// False in tests: then nothing may open the microphone or the speakers, whatever is asked.
    pub devices: bool,
    pub out: Out,
    /// The name to wake at, if it should.
    pub wake: Option<String>,
    /// Other ways that name was heard, which count as well.
    pub sounds: Vec<String>,
    /// Tests only: stands in for the microphone that waits for the name.
    pub wake_wav: Option<PathBuf>,
    /// Off only in tests, to see what the words while talking cost.
    pub live: bool,
    /// Writes to the log, which is kept for so many days.
    pub log: bool,
    pub days: u32,
}

impl Setup {
    /// A request that began with the name, without it.
    pub fn after_name<'a>(&self, text: &'a str) -> &'a str {
        self.wake.as_ref().and_then(|n| after_any(text, n, &self.sounds)).unwrap_or(text)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Order {
    Setup(Setup),
    Names { names: Vec<String>, apps: Vec<String> },
    /// `wav` stands in for the microphone in tests.
    Listen { wav: Option<PathBuf> },
    Release,
    /// Listen for this name for a while and tell what was heard, or stop that.
    TryName { name: Option<String> },
    Say { text: String, tone: Tone },
    Hush,
    /// Load the voice, say nothing.
    Warm,
}

/// What the listening and talking sides share, behind one lock so that events leave in a sensible order.
pub struct Shared {
    pub setup: Setup,
    now: Mutex<Now>,
    quiet: Condvar,
    whisper: Mutex<Option<Arc<Whisper>>>,
    /// Sound from the moment the name was said until the real listening begins.
    /// The number is how much of it was only the name.
    kept: Mutex<Option<(Vec<u8>, usize)>>,
}

impl Now {
    fn idle(&self) -> bool {
        self.listening == 0 && self.trying.is_none() && !self.talking()
    }
    fn talking(&self) -> bool {
        self.speaking || self.playing || self.texts > 0
    }
    /// The only place that says so, which is why it is said once.
    fn end_try(&mut self) {
        if self.trying.take().is_some() {
            emit(Event::NameHeard { text: String::new(), ok: false });
        }
    }
}

#[derive(Default)]
struct Now {
    /// Presses of the talk key that are not finished yet.
    listening: u32,
    /// `State::Speaking` has been sent and not taken back.
    speaking: bool,
    /// Sound may still be coming out.
    playing: bool,
    /// Texts accepted and not finished or dropped yet.
    texts: u32,
    /// Counts hushes. Text from before the last one is never spoken.
    turn: u64,
    /// The number of the try of the name that is going on.
    trying: Option<u32>,
    tries: u32,
}

pub fn emit(e: Event) {
    let Ok(line) = serde_json::to_string(&e) else { return };
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{line}").and_then(|_| out.flush()).is_err() {
        // Nobody is listening any more.
        std::process::exit(0);
    }
}

/// Lines for the log on their way to the disk.
static LOG: Mutex<Option<Sender<(&'static str, String)>>> = Mutex::new(None);

/// Written by a thread of its own: a disk that is slow to answer must not hold up what somebody said.
pub fn log(part: &'static str, what: impl Display) {
    if let Some(to) = &*LOG.lock().unwrap() {
        let _ = to.send((part, what.to_string()));
    }
}

fn start_log(days: u32) -> thread::JoinHandle<()> {
    let (tx, rx) = channel();
    *LOG.lock().unwrap() = Some(tx);
    thread::spawn(move || {
        trace::start(true, days);
        rx.iter().for_each(|(part, what)| trace::log(part, what));
    })
}

fn state(state: State) {
    emit(Event::State { state });
}

pub fn problem(text: String) {
    log("voice", format_args!("problem: {text}"));
    emit(Event::Note { job: NO_JOB, text, problem: true });
}

impl Shared {
    /// Loaded when first needed; it takes about a second.
    pub fn whisper(&self) -> Result<Arc<Whisper>, String> {
        let mut held = self.whisper.lock().unwrap();
        if let Some(w) = &*held {
            return Ok(w.clone());
        }
        let began = Instant::now();
        let new = Arc::new(Whisper::open().map_err(|e| format!("Speech could not be understood: {e}"))?);
        log("voice", format_args!("speech model loaded in {} ms", began.elapsed().as_millis()));
        Ok(held.insert(new).clone())
    }
    /// Neither listening nor talking.
    pub fn idle(&self) -> bool {
        self.now.lock().unwrap().idle()
    }
    pub fn wait_idle(&self) {
        drop(self.quiet.wait_while(self.now.lock().unwrap(), |n| !n.idle()).unwrap());
    }
    /// Keeps the sound for the listening that follows. False when something else has begun meanwhile.
    pub fn wake(&self, sound: Vec<u8>, name: usize) -> bool {
        let now = self.now.lock().unwrap();
        if now.idle() {
            *self.kept.lock().unwrap() = Some((sound, name));
            emit(Event::Woken);
        }
        now.idle()
    }
    /// A new try takes the place of one that is going on, which then ends without a word.
    fn begin_try(&self) -> u32 {
        let mut now = self.now.lock().unwrap();
        now.tries += 1;
        now.trying = Some(now.tries);
        if now.listening > 0 {
            now.end_try();
        }
        now.tries
    }
    pub fn trying(&self, number: u32) -> bool {
        self.now.lock().unwrap().trying == Some(number)
    }
    pub fn talking(&self) -> bool {
        self.now.lock().unwrap().talking()
    }
    pub fn tried(&self, number: u32, text: String, ok: bool) {
        let now = self.now.lock().unwrap();
        if now.trying == Some(number) {
            emit(Event::NameHeard { text, ok });
        }
    }
    /// This one, or whichever is going on.
    pub fn end_try(&self, number: Option<u32>) {
        let mut now = self.now.lock().unwrap();
        if number.is_none() || now.trying == number {
            now.end_try();
            self.quiet.notify_all();
        }
    }
    /// False once the listening has taken what was kept.
    pub fn keep_more(&self, sound: &[u8]) -> bool {
        self.kept.lock().unwrap().as_mut().map(|k| k.0.extend_from_slice(sound)).is_some()
    }
    pub fn forget(&self) {
        self.kept.lock().unwrap().take();
    }
    fn hush(&self) {
        let mut now = self.now.lock().unwrap();
        now.turn += 1;
        if std::mem::take(&mut now.speaking) {
            state(State::Ready);
        }
        self.quiet.notify_all();
    }
    /// Returns once it is quiet, so DeepDive never hears itself.
    fn begin_listening(&self) {
        let mut now = self.now.lock().unwrap();
        now.end_try();
        now.listening += 1;
        now.turn += 1;
        now.speaking = false;
        drop(self.quiet.wait_timeout_while(now, Duration::from_millis(300), |n| n.playing));
    }
    fn end_listening(&self, then: Option<Event>) {
        let mut now = self.now.lock().unwrap();
        now.listening -= 1;
        if now.listening == 0 {
            state(State::Ready);
        }
        self.quiet.notify_all();
        // After `Ready`, so that what the words start is not hidden by it.
        then.into_iter().for_each(emit);
    }
    /// The number to send along with a text, unless the person is talking.
    fn may_speak(&self) -> Option<u64> {
        let mut now = self.now.lock().unwrap();
        (now.listening == 0).then(|| {
            now.texts += 1;
            now.turn
        })
    }
    pub fn current(&self, turn: u64) -> bool {
        self.now.lock().unwrap().turn == turn
    }
    /// Asked before each piece of sound.
    pub fn may_play(&self, turn: u64) -> bool {
        let mut now = self.now.lock().unwrap();
        if now.turn != turn {
            return false;
        }
        now.playing = true;
        if !std::mem::replace(&mut now.speaking, true) {
            state(State::Speaking);
        }
        true
    }
    /// Nothing comes after this text, so what is playing should be played to its end.
    pub fn last_text(&self, turn: u64) -> bool {
        let now = self.now.lock().unwrap();
        now.turn == turn && now.texts == 1
    }
    pub fn silent(&self) {
        self.now.lock().unwrap().playing = false;
        self.quiet.notify_all();
    }
    /// One text is done with. True when the sound device can be closed.
    pub fn finished_speaking(&self, turn: u64) -> bool {
        let mut now = self.now.lock().unwrap();
        now.texts -= 1;
        let old = now.turn != turn;
        if !old && now.texts == 0 && std::mem::take(&mut now.speaking) {
            state(State::Ready);
        }
        let done = old || now.texts == 0;
        if done {
            now.playing = false;
            self.quiet.notify_all();
        }
        done
    }
    pub fn speech_failed(&self, turn: u64, why: &str) {
        let mut now = self.now.lock().unwrap();
        if now.turn == turn {
            now.turn += 1;
            now.speaking = false;
            problem(why.into());
            state(State::Ready);
            self.quiet.notify_all();
        }
    }
}

pub fn com() {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

pub fn run() -> i32 {
    com();
    let mut orders = std::io::stdin().lock().lines().map_while(Result::ok).filter_map(|l| serde_json::from_str::<Order>(&l).ok());
    let Some(Order::Setup(setup)) = orders.next() else { return 2 };
    let writer = setup.log.then(|| start_log(setup.days));
    log("voice", format_args!("helper started, language {}, {}", setup.language, if setup.wake.is_some() { "waits for its name" } else { "does not wait for a name" }));
    let shared = Arc::new(Shared { setup, now: Mutex::default(), quiet: Condvar::new(), whisper: Mutex::default(), kept: Mutex::default() });
    if let Some(name) = shared.setup.wake.clone() {
        let shared = shared.clone();
        thread::spawn(move || {
            com();
            wake::watch(shared, name);
        });
    }
    let Ok(board) = Board::new() else { return 1 };
    let board = Arc::new(board);
    let mut ear: Option<Sender<Arc<Sound>>> = None;
    let mut mouth = None;
    let mut sound: Option<Arc<Sound>> = None;
    for order in orders {
        match order {
            Order::Setup(_) => {}
            Order::Names { names, apps } => board.set(Names { names, apps }),
            Order::Listen { wav } => {
                if sound.is_some() {
                    continue;
                }
                shared.begin_listening();
                // Looked up first, so the microphone never opens for nothing.
                if let Err(why) = if whisper::knows(&shared.setup.language) { Ok(()) } else { find(&shared.setup.language).map(drop) } {
                    problem(why);
                    shared.end_listening(None);
                    continue;
                }
                let new = Arc::<Sound>::default();
                sound = Some(new.clone());
                let (s, setup) = (new.clone(), shared.clone());
                thread::spawn(move || {
                    com();
                    if let Err(why) = record(wav.as_deref(), &s, &setup) {
                        problem(why);
                    }
                    s.end();
                });
                let _ = ear.get_or_insert_with(|| listen_thread(shared.clone(), board.clone())).send(new);
            }
            Order::Release => {
                if let Some(s) = sound.take() {
                    s.release();
                    log("voice", "the person let go");
                }
            }
            Order::TryName { name: None } => shared.end_try(None),
            Order::TryName { name: Some(name) } => {
                let (shared, number) = (shared.clone(), shared.begin_try());
                thread::spawn(move || {
                    com();
                    wake::try_name(&shared, &name, number);
                });
            }
            Order::Say { text, tone } => {
                if let Some(turn) = shared.may_speak() {
                    let _ = mouth.get_or_insert_with(|| mouth::start(shared.clone())).send((turn, text, tone));
                }
            }
            Order::Hush => shared.hush(),
            // An empty text loads the voice and is over at once.
            Order::Warm => {
                if let Some(turn) = shared.may_speak() {
                    let _ = mouth.get_or_insert_with(|| mouth::start(shared.clone())).send((turn, String::new(), Tone::Plain));
                }
            }
        }
    }
    log("voice", "helper ends: DeepDive needs it no more");
    LOG.lock().unwrap().take();
    let _ = writer.map(|w| w.join());
    0
}

/// Loading the recogniser takes a moment. Sound is recorded meanwhile, so the first word is not lost.
fn listen_thread(shared: Arc<Shared>, board: Arc<Board>) -> Sender<Arc<Sound>> {
    let (tx, rx) = channel::<Arc<Sound>>();
    thread::spawn(move || {
        com();
        let mut ear: Option<Ear> = None;
        for sound in rx {
            let heard = match &mut ear {
                _ if whisper::knows(&shared.setup.language) => understand(&shared, &board, &sound),
                Some(e) => e.hear(&sound, &board),
                None => Ear::new(&shared.setup.language).and_then(|e| ear.insert(e).hear(&sound, &board)),
            };
            sound.end();
            if heard.is_err() {
                ear = None;
            }
            // Whatever happened, nothing may start before the person has let go.
            sound.wait_released();
            let took = sound.released().map_or(0, |r| r.elapsed().as_millis());
            match &heard {
                Ok(Some((text, sure))) => log("voice", format_args!("heard, {took} ms after letting go, {:.0}% sure: {}", sure * 100.0, trace::request(text))),
                Ok(None) => log("voice", format_args!("heard nothing, {took} ms after letting go")),
                Err(_) => {} // logged as a problem
            }
            shared.end_listening(Some(match heard {
                Ok(Some((text, confidence))) => Event::Heard { text, confidence },
                Ok(None) if sound.dead() => Event::Note { job: NO_JOB, text: "Your microphone gives no sound at all. Check that it is not muted, and that Windows uses the right one under Settings, System, Sound.".into(), problem: true },
                Ok(None) => Event::Note { job: NO_JOB, text: "Nothing was heard.".into(), problem: true },
                Err(text) => {
                    log("voice", format_args!("problem: {text}"));
                    Event::Note { job: NO_JOB, text, problem: true }
                }
            }));
        }
    });
    tx
}

fn understand(shared: &Shared, board: &Board, sound: &Sound) -> Result<Option<(String, f32)>, String> {
    // Loaded while the person is still talking.
    let whisper = shared.whisper()?;
    if shared.setup.live {
        live::words(shared, board, sound, &whisper);
    }
    let all = sound.whole();
    // By now the names on screen are known, even when they came late.
    let names = board.latest();
    log("voice", format_args!("{:.1} s of sound to understand, with {} names on screen and {} apps as hints", all.len() as f32 / BYTES_PER_SECOND as f32, names.names.len(), names.apps.len()));
    let Some(said) = whisper.hear(&all, &names, None)? else { return Ok(None) };
    let text = written(if sound.named() { shared.setup.after_name(&said.text) } else { &said.text }, &names);
    // Whisper is sure of 0.7 where Windows would say 0.8, which is where the rest of DeepDive starts to trust: measured,
    // 9 of 10 right requests are above that and 1 of 10 wrong ones.
    Ok((!text.is_empty()).then_some((text, said.sure.powf(0.63))))
}

type Source = Box<dyn FnMut(&mut [u8]) -> Result<(), String>>;

/// The microphone, or a file that stands in for it.
pub fn source(wav: Option<&Path>, devices: bool) -> Result<Source, String> {
    match wav {
        Some(file) => Ok(Box::new(pretend_microphone(file)?)),
        None if !devices => Err("The microphone is switched off for this run.".into()),
        None => {
            let mut mic = Mic::open()?;
            Ok(Box::new(move |to| mic.read(to)))
        }
    }
}

/// Fills `sound` until the person lets go, reporting loudness on the way.
fn record(wav: Option<&Path>, sound: &Sound, shared: &Shared) -> Result<(), String> {
    let mut source = source(wav, shared.setup.devices)?;
    state(State::Listening);
    log("voice", "listening");
    let mut slice = [0u8; SLICE];
    let (mut total, mut tail) = (0, TAIL);
    let (mut room, mut loudest) = (Room::quiet(), 0f32);
    let mut dead = wav.is_none();
    while !sound.ended() {
        if sound.released().is_some() {
            if tail == 0 {
                break;
            }
            tail -= 1;
        }
        source(&mut slice)?;
        if total == 0 {
            if let Some((before, name)) = shared.kept.lock().unwrap().take() {
                sound.set_named();
                for (i, s) in before.chunks(SLICE).enumerate() {
                    let level = loudness(s);
                    let new = i * SLICE >= name;
                    sound.add(s, level > 0.0 && room.loud(level) && new);
                    // Whoever waits for the end of the request has to know that part of it has been said already.
                    if new {
                        emit(Event::Loudness { level });
                    }
                }
            }
        }
        let level = loudness(&slice);
        // Perfect silence, as from a microphone that is just opening, says nothing about the room.
        sound.add(&slice, level > 0.0 && room.loud(level));
        dead &= slice.iter().all(|b| *b == 0);
        loudest = loudest.max(level);
        emit(Event::Loudness { level });
        total += SLICE;
        if total >= LONGEST {
            // Close the microphone now, but wait for the person before anything is made of it.
            drop(source);
            log("voice", "the microphone closed by itself after a minute");
            sound.wait_released();
            return Ok(());
        }
    }
    if dead && total >= BYTES_PER_SECOND as usize {
        sound.set_dead();
    }
    log("voice", format_args!("recorded {:.2} s, loudest {loudest:.2} of 1", total as f32 / BYTES_PER_SECOND as f32));
    Ok(())
}

/// How loud it is when nobody speaks: the quietest moment of the last two seconds, which hold at least one gap between words.
#[derive(Default)]
pub struct Room(VecDeque<f32>);

impl Room {
    /// Louder than the room by 9 decibels, as in `story::Quiet`.
    const ABOVE: f32 = 0.15;
    const FAINT: f32 = 0.12;

    /// Not known yet, but quieter than a person: some talk as soon as they press the key.
    fn quiet() -> Self {
        Self([0.4].into())
    }
    pub fn loud(&mut self, level: f32) -> bool {
        self.0.push_back(level);
        if self.0.len() > 40 {
            self.0.pop_front();
        }
        level > (self.0.iter().copied().fold(1.0, f32::min) + Self::ABOVE).max(Self::FAINT)
    }
}

/// 0 for silence, 1 for as loud as it gets, even steps to the ear in between.
pub fn loudness(slice: &[u8]) -> f32 {
    let samples = slice.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f64 / 32768.0);
    let power = samples.map(|s| s * s).sum::<f64>() / (slice.len() / 2) as f64;
    ((10.0 * power.max(1e-9).log10() + 60.0) / 60.0).clamp(0.0, 1.0) as f32
}

/// A sound file at the speed of a person, then silence, just as a microphone would give it.
fn pretend_microphone(file: &Path) -> Result<impl FnMut(&mut [u8]) -> Result<(), String>, String> {
    let all = std::fs::read(file).map_err(|e| e.to_string())?;
    let at = all.windows(4).position(|w| w == b"data").ok_or("not a sound file")? + 8;
    let (mut data, mut due) = (all[at..].to_vec(), Instant::now());
    data.reverse();
    Ok(move |to: &mut [u8]| {
        due += Duration::from_secs_f64(to.len() as f64 / BYTES_PER_SECOND as f64);
        thread::sleep(due.saturating_duration_since(Instant::now()));
        to.fill_with(|| data.pop().unwrap_or(0));
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loudness_is_from_0_to_1() {
        let wave = |size: i16| [size, -size].repeat(800).iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>();
        assert_eq!(loudness(&wave(0)), 0.0);
        assert!(loudness(&wave(32767)) > 0.99);
        let (quiet, talk) = (loudness(&wave(100)), loudness(&wave(3000)));
        assert!(quiet > 0.05 && quiet < 0.3 && talk > 0.6 && talk < 0.8, "{quiet} {talk}");
    }

    #[test]
    fn devices_stay_closed_when_told_so() {
        assert!(source(None, false).err().unwrap().contains("switched off"));
    }
}
