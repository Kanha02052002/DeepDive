//! The helper process: `deepdive-app.exe voice-helper`. It holds the speech engines, which need tens of megabytes,
//! and leaves when its input closes. One JSON order per line comes in, one JSON event per line goes out.

use crate::{
    ear::{find, Board, Ear, Names},
    mouth,
    stream::{format, Sound, BYTES_PER_SECOND, SLICE, WAVE},
};
use deepdive_types::{Event, State, Tone};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, Write},
    path::{Path, PathBuf},
    sync::{
        mpsc::{channel, Sender},
        Arc, Condvar, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Media::Speech::*,
    System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED},
};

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
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Order {
    Setup(Setup),
    Names { names: Vec<String>, apps: Vec<String> },
    /// `wav` stands in for the microphone in tests.
    Listen { wav: Option<PathBuf> },
    Release,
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
}

fn emit(e: Event) {
    let Ok(line) = serde_json::to_string(&e) else { return };
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{line}").and_then(|_| out.flush()).is_err() {
        // Nobody is listening any more.
        std::process::exit(0);
    }
}

fn state(state: State) {
    emit(Event::State { state });
}

pub fn problem(text: String) {
    emit(Event::Note { job: NO_JOB, text, problem: true });
}

impl Shared {
    fn hush(&self) {
        let mut now = self.now.lock().unwrap();
        now.turn += 1;
        if std::mem::take(&mut now.speaking) {
            state(State::Ready);
        }
    }
    /// Returns once it is quiet, so DeepDive never hears itself.
    fn begin_listening(&self) {
        let mut now = self.now.lock().unwrap();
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
    let shared = Arc::new(Shared { setup, now: Mutex::default(), quiet: Condvar::new() });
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
                if let Err(why) = find(&shared.setup.language) {
                    problem(why);
                    shared.end_listening(None);
                    continue;
                }
                let new = Arc::<Sound>::default();
                sound = Some(new.clone());
                let (s, setup) = (new.clone(), shared.clone());
                thread::spawn(move || {
                    com();
                    if let Err(why) = record(wav.as_deref(), &s, setup.setup.devices) {
                        problem(why);
                    }
                    s.end();
                });
                let _ = ear.get_or_insert_with(|| listen_thread(shared.clone(), board.clone())).send(new);
            }
            Order::Release => {
                if let Some(s) = sound.take() {
                    s.release();
                }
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
                Some(e) => e.hear(&sound, &board),
                None => Ear::new(&shared.setup.language).and_then(|e| ear.insert(e).hear(&sound, &board)),
            };
            sound.end();
            if heard.is_err() {
                ear = None;
            }
            // Whatever happened, nothing may start before the person has let go.
            sound.wait_released();
            shared.end_listening(Some(match heard {
                Ok(Some((text, confidence))) => Event::Heard { text, confidence },
                Ok(None) => Event::Note { job: NO_JOB, text: "Nothing was heard.".into(), problem: true },
                Err(text) => Event::Note { job: NO_JOB, text, problem: true },
            }));
        }
    });
    tx
}

/// Fills `sound` until the person lets go, reporting loudness on the way.
fn record(wav: Option<&Path>, sound: &Sound, devices: bool) -> Result<(), String> {
    let mut source: Box<dyn FnMut(&mut [u8]) -> Result<(), String>> = match wav {
        Some(file) => Box::new(pretend_microphone(file)?),
        None if !devices => return Err("The microphone is switched off for this run.".into()),
        None => Box::new(microphone()?),
    };
    state(State::Listening);
    let mut slice = [0u8; SLICE];
    let (mut total, mut tail) = (0, TAIL);
    while !sound.ended() {
        if sound.released().is_some() {
            if tail == 0 {
                break;
            }
            tail -= 1;
        }
        source(&mut slice)?;
        sound.add(&slice);
        emit(Event::Loudness { level: loudness(&slice) });
        total += SLICE;
        if total >= LONGEST {
            // Close the microphone now, but wait for the person before anything is made of it.
            drop(source);
            sound.wait_released();
            return Ok(());
        }
    }
    Ok(())
}

/// 0 for silence, 1 for as loud as it gets, even steps to the ear in between.
fn loudness(slice: &[u8]) -> f32 {
    let samples = slice.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f64 / 32768.0);
    let power = samples.map(|s| s * s).sum::<f64>() / (slice.len() / 2) as f64;
    ((10.0 * power.max(1e-9).log10() + 60.0) / 60.0).clamp(0.0, 1.0) as f32
}

struct Open(ISpAudio);
impl Drop for Open {
    fn drop(&mut self) {
        unsafe { drop(self.0.SetState(SPAS_CLOSED, 0)) };
    }
}

fn microphone() -> Result<impl FnMut(&mut [u8]) -> Result<(), String>, String> {
    let bad = |e: windows_core::Error| {
        format!(
            "Windows could not open the microphone: {}. Check that one is connected, and that Settings, Privacy & security, \
             Microphone lets desktop apps use it.",
            e.message()
        )
    };
    let open = || unsafe {
        let mic = Open(CoCreateInstance(&SpMMAudioIn, None, CLSCTX_ALL)?);
        mic.0.SetFormat(&WAVE, &format())?;
        mic.0.SetState(SPAS_RUN, 0)?;
        Ok(mic)
    };
    let mic = open().map_err(bad)?;
    Ok(move |to: &mut [u8]| {
        let mut done = 0;
        while done < to.len() {
            let mut got = 0u32;
            unsafe { mic.0.Read(to[done..].as_mut_ptr() as _, (to.len() - done) as u32, Some(&mut got)).ok() }.map_err(bad)?;
            if got == 0 {
                return Err("The microphone stopped.".into());
            }
            done += got as usize;
        }
        Ok(())
    })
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
        assert!(record(None, &Sound::default(), false).unwrap_err().contains("switched off"));
    }
}
