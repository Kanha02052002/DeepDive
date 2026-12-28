//! Voice from end to end, through a real helper process, with computer-made speech from files.
//! The microphone and the speakers are never opened: every `Voice` here is built with a `Rig`, which forbids it.

use deepdive_types::{config, Event, State, Tone};
use deepdive_voice::{speak_to_file, Out, Rig, Sentences, Voice};
use std::{
    cell::RefCell,
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{channel, Receiver, RecvTimeoutError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{CloseHandle, FILETIME, HANDLE},
    System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::*,
    },
};

const NAMES: &[&str] = &["File", "Edit", "View", "Bold", "Italic", "Settings", "Save draft", "Network & internet", "Dark theme"];
const APPS: &[&str] = &["Notepad", "Calculator", "Paint", "Settings"];
const SAID: &[&str] = &[
    "open notepad", "click bold", "click the dark theme", "open the view", "press control s", "scroll down", "click network internet",
    "select save draft", "type hello world", "search for red shoes",
];

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}
fn list(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

struct Bench {
    voice: Voice,
    events: Receiver<(Instant, Event)>,
    log: PathBuf,
    /// Every text that came while the person was still talking.
    live: RefCell<Vec<(Instant, String)>>,
}

fn bench(dir: &Path, name: &str, change: impl FnOnce(&mut config::Voice, &mut Rig)) -> Bench {
    let log = dir.join(format!("{name}.log"));
    let mut config = config::Voice { talk_back: true, speaker: "windows".into(), ..Default::default() };
    let mut rig = Rig { out: Out::Pretend { log: log.clone() }, warm: ms(60_000), wake_wav: None, live: true, log: std::env::var("VOICE_LOG").is_ok() };
    change(&mut config, &mut rig);
    let (tx, events) = channel();
    let voice = Voice::rigged(&config, move |e| drop(tx.send((Instant::now(), e))), rig);
    Bench { voice, events, log, live: RefCell::default() }
}

impl Bench {
    fn named(self) -> Self {
        self.voice.prepare(&list(NAMES), &list(APPS));
        self
    }
    /// Skips loudness, which arrives all the time, and puts aside the words that come while talking.
    fn next(&self, limit: Duration) -> Option<(Instant, Event)> {
        let end = Instant::now() + limit;
        loop {
            match self.events.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok((_, Event::Loudness { .. })) => {}
                Ok((at, Event::Hearing { text })) => self.live.borrow_mut().push((at, text)),
                Ok(e) => return Some(e),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return None,
            }
        }
    }
    fn state(&self, want: State) -> Instant {
        let (at, e) = self.next(ms(10_000)).unwrap_or_else(|| panic!("no event while waiting for {want:?}"));
        assert_eq!(e, Event::State { state: want });
        at
    }
    fn problem(&self) -> String {
        match self.next(ms(10_000)) {
            Some((_, Event::Note { job: 0, text, problem: true })) => text,
            other => panic!("expected a problem, got {other:?}"),
        }
    }
    fn heard(&self) -> (Instant, String, f32) {
        self.state(State::Ready);
        match self.next(ms(1000)) {
            Some((at, Event::Heard { text, confidence })) => (at, text, confidence),
            other => panic!("expected words, got {other:?}"),
        }
    }
    /// Holds the key for as long as the file lasts. Gives the words, their confidence and the time from release to text.
    fn say(&self, wav: &Path) -> (String, f32, Duration) {
        self.voice.listen_to(wav);
        self.state(State::Listening);
        std::thread::sleep(length(wav));
        let released = Instant::now();
        self.voice.listen(false);
        let (at, text, sure) = self.heard();
        assert!(at > released);
        (text, sure, at - released)
    }
    /// When the pretend speakers took sound, in milliseconds since 1970.
    fn played(&self) -> Vec<u128> {
        fs::read_to_string(&self.log).unwrap_or_default().lines().filter(|l| !l.ends_with("stop")).filter_map(|l| l.split(' ').next()?.parse().ok()).collect()
    }
}

fn length(wav: &Path) -> Duration {
    Duration::from_secs_f64((fs::metadata(wav).unwrap().len() - 44) as f64 / 32000.0)
}
/// Whisper begins like a sentence. Only that first letter may differ; names have to be as they are on screen.
fn small(text: &str) -> String {
    let mut c = text.chars();
    c.next().map_or(String::new(), |f| f.to_lowercase().chain(c).collect())
}
fn now() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis()
}
fn made(dir: &Path, text: &str) -> PathBuf {
    // Windows takes no file name longer than 255 letters.
    let name: String = text.replace(|c: char| !c.is_alphanumeric(), "_").chars().take(80).collect();
    let file = dir.join(format!("{name}{}.wav", text.len()));
    if !file.exists() {
        speak_to_file(text, &file).unwrap();
    }
    file
}
/// Wraps samples as a WAV file.
fn wrap(file: &Path, samples: &[u8]) {
    let (n, mut b) = (samples.len() as u32, Vec::new());
    b.extend_from_slice(b"RIFF");
    b.extend((36 + n).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data");
    b.extend(n.to_le_bytes());
    b.extend_from_slice(samples);
    fs::write(file, b).unwrap();
}

struct Process(HANDLE);
impl Drop for Process {
    fn drop(&mut self) {
        unsafe { drop(CloseHandle(self.0)) };
    }
}
impl Process {
    fn open(pid: u32) -> Self {
        assert_ne!(pid, 0, "no helper, or it is not tied to its parent");
        let rights = PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
        Self(unsafe { OpenProcess(rights, false, pid) }.unwrap())
    }
    fn gone_within(&self, limit: Duration) -> bool {
        unsafe { WaitForSingleObject(self.0, limit.as_millis() as u32) }.0 == 0
    }
    /// Only ever used on helpers that these tests started.
    fn kill(&self) {
        unsafe { TerminateProcess(self.0, 9) }.unwrap();
    }
    /// Private working set and private commit, in MB.
    fn memory(&self) -> (f64, f64) {
        // PROCESS_MEMORY_COUNTERS_EX2, which these bindings do not have yet.
        #[repr(C)]
        #[derive(Default)]
        struct Ex2 {
            base: PROCESS_MEMORY_COUNTERS,
            private: usize,
            private_working_set: usize,
            shared_commit: u64,
        }
        let mut m = Ex2::default();
        assert!(unsafe { K32GetProcessMemoryInfo(self.0, &mut m as *mut _ as _, size_of::<Ex2>() as u32) }.as_bool());
        (m.private_working_set as f64 / 1048576.0, m.private as f64 / 1048576.0)
    }
    fn cpu(&self) -> Duration {
        let mut t = [FILETIME::default(); 4];
        let [a, b, c, d] = &mut t;
        unsafe { GetProcessTimes(self.0, a, b, c, d) }.unwrap();
        let ticks = |f: &FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
        Duration::from_nanos((ticks(&t[2]) + ticks(&t[3])) * 100)
    }
}

fn hears_commands(dir: &Path) {
    let files: Vec<_> = SAID.iter().map(|s| made(dir, s)).collect();
    let me = Process(unsafe { GetCurrentProcess() });
    let before = me.memory();
    let b = bench(dir, "commands", |_, _| {}).named();
    let start = Instant::now();
    b.voice.listen_to(&files[0]);
    let open = b.state(State::Listening) - start;
    std::thread::sleep(length(&files[0]));
    b.voice.listen(false);
    let cold = Instant::now();
    let first = b.heard();
    println!("  helper started and recording after {open:?}; first text {:?} after release ({})", first.0 - cold, first.1);
    assert_eq!(first.1.to_lowercase(), SAID[0]);

    let helper = Process::open(b.voice.helper_pid());
    let (work, wall) = (helper.cpu(), Instant::now());
    let (mut right, mut times) = (0, Vec::new());
    for (said, file) in SAID.iter().zip(&files) {
        let (text, sure, took) = b.say(file);
        right += (text.to_lowercase() == said.replace("control s", "ctrl+s")) as u32;
        times.push(took);
        println!("  said: {said:24} heard: {text} ({:.0}%, {} ms)", sure * 100.0, took.as_millis());
    }
    times.sort();
    println!("  {right}/{} right; release to text: middle {} ms, worst {} ms", SAID.len(), times[5].as_millis(), times[9].as_millis());
    println!("  helper while listening: {:.1}% of one core", (helper.cpu() - work).as_secs_f64() / wall.elapsed().as_secs_f64() * 100.0);
    let (after, big) = (me.memory(), helper.memory());
    println!("  private working set and commit: main side +{:.2} / +{:.2} MB, helper {:.1} / {:.1} MB", after.0 - before.0, after.1 - before.1, big.0, big.1);
    let (work, wall) = (helper.cpu(), Instant::now());
    std::thread::sleep(ms(2000));
    println!("  helper while idle: {:.1}% of one core", (helper.cpu() - work).as_secs_f64() / wall.elapsed().as_secs_f64() * 100.0);
    assert_eq!(right, 10);
    std::mem::forget(me); // a pretend handle, not to be closed
}

/// People let go as they finish the last word, not after the pause that computer voices add.
fn released_with_the_last_sound(dir: &Path) {
    let b = bench(dir, "short", |_, _| {}).named();
    let (mut right, mut times) = (0, Vec::new());
    for said in SAID {
        let all = fs::read(made(dir, said)).unwrap();
        let loud = all[44..].chunks_exact(2).rposition(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 300).unwrap();
        let file = dir.join("short.wav");
        wrap(&file, &all[44..46 + loud * 2]);
        let (text, _, took) = b.say(&file);
        let good = text.to_lowercase() == said.replace("control s", "ctrl+s");
        if !good {
            println!("  said: {said:24} heard: {text}");
        }
        right += good as u32;
        times.push(took);
    }
    times.sort();
    println!("  {right}/{} right; release to text: middle {} ms, worst {} ms", SAID.len(), times[5].as_millis(), times[9].as_millis());
    assert!(right >= 9);
}

fn waits_for_release(dir: &Path) {
    let b = bench(dir, "hold", |_, _| {}).named();
    b.voice.listen_to(&made(dir, "click bold"));
    let start = b.state(State::Listening);
    // The words end after about a second, and the pause after them is long enough to end a phrase.
    let (mut levels, mut loudest) = (0, 0f32);
    while start.elapsed() < ms(3000) {
        match b.events.recv_timeout(ms(200)) {
            Ok((_, Event::Loudness { level })) => {
                levels += 1;
                loudest = loudest.max(level);
                assert!((0.0..=1.0).contains(&level));
            }
            Ok((_, Event::Hearing { .. })) => {}
            other => panic!("before release: {other:?}"),
        }
    }
    println!("  {:.1} loudness readings a second, loudest {loudest:.2}", levels as f64 / 3.0);
    assert!((50..=65).contains(&levels) && loudest > 0.5, "{levels}");
    b.voice.listen(false);
    assert_eq!(small(&b.heard().1), "click Bold");
    assert!(b.next(ms(300)).is_none());
}

fn pressed_again_at_once(dir: &Path) {
    let b = bench(dir, "again", |_, _| {}).named();
    let (one, two) = (made(dir, "click bold"), made(dir, "scroll down"));
    b.voice.listen_to(&one);
    b.state(State::Listening);
    std::thread::sleep(length(&one));
    b.voice.listen(false);
    b.voice.listen_to(&two);
    b.voice.listen_to(&two); // a second press without a release changes nothing
    let start = Instant::now();
    let mut heard = Vec::new();
    let mut released = false;
    while heard.len() < 2 {
        if !released && start.elapsed() > length(&two) {
            b.voice.listen(false);
            released = true;
        }
        if let Some((_, Event::Heard { text, .. })) = b.next(ms(100)) {
            heard.push(text);
        }
        assert!(start.elapsed() < ms(10_000), "{heard:?}");
    }
    assert_eq!(heard.iter().map(|h| small(h)).collect::<Vec<_>>(), ["click Bold", "scroll down"]);
}

fn names_may_come_late(dir: &Path) {
    let b = bench(dir, "late", |_, _| {});
    let file = made(dir, "click the dark theme");
    b.voice.listen_to(&file);
    b.state(State::Listening);
    std::thread::sleep(length(&file) - ms(150));
    b.voice.prepare(&list(NAMES), &list(APPS));
    std::thread::sleep(ms(150));
    let released = Instant::now();
    b.voice.listen(false);
    let (at, text, sure) = b.heard();
    println!("  names 150 ms before release: {text} ({:.0}%), {} ms after release, cold", sure * 100.0, (at - released).as_millis());
    assert_eq!(small(&text), "click the Dark theme");
}

fn silence_is_not_a_request(dir: &Path) {
    let b = bench(dir, "silence", |_, _| {}).named();
    let still = dir.join("still.wav");
    wrap(&still, &vec![0; 32_000]);
    // A quiet hiss, as from a real microphone.
    let mut n = 1u32;
    let hiss: Vec<u8> = (0..48_000)
        .flat_map(|_| {
            n = n.wrapping_mul(1664525).wrapping_add(1013904223);
            ((n >> 16) as i16 / 400).to_le_bytes()
        })
        .collect();
    let noisy = dir.join("hiss.wav");
    wrap(&noisy, &hiss);
    for file in [&still, &noisy] {
        b.voice.listen_to(file);
        b.state(State::Listening);
        std::thread::sleep(length(file));
        b.voice.listen(false);
        b.state(State::Ready);
        assert_eq!(b.problem(), "Nothing was heard.");
    }
    // Let go straight away.
    b.voice.listen_to(&still);
    b.voice.listen(false);
    b.state(State::Listening);
    b.state(State::Ready);
    assert_eq!(b.problem(), "Nothing was heard.");
}

/// Words that are on no button: Windows' old recogniser bent these towards what was on screen.
fn hears_what_was_said_not_what_is_on_screen(dir: &Path) {
    let b = bench(dir, "said", |_, _| {}).named();
    for said in ["can you summarize the last email from my manager", "how much space is left on my computer", "tell me a story about a sailor"] {
        let (text, sure, took) = b.say(&made(dir, said));
        println!("  {text} ({:.0}%, {} ms)", sure * 100.0, took.as_millis());
        assert_eq!(text.to_lowercase().replace(['?', ',', '-'], ""), said);
    }
}

/// A pause for thought and a sentence longer than the 30 seconds the model hears at a time.
fn long_talk_is_heard_to_the_end(dir: &Path) {
    let b = bench(dir, "long", |_, _| {});
    let one = "The first part of this message is about the weather in the mountains. ";
    let file = made(dir, &format!("{}The very last words are purple elephant.", one.repeat(9)));
    assert!(length(&file) > ms(31_000), "{:?}", length(&file));
    let (text, _, took) = b.say(&file);
    println!("  {:.0} s of talk, {} ms: ...{}", length(&file).as_secs_f64(), took.as_millis(), &text[text.len().saturating_sub(60)..]);
    let text = text.to_lowercase();
    assert!(text.ends_with("purple elephant") && text.matches("mountains").count() == 9, "{text}");
}

fn wakes_at_its_name(dir: &Path) {
    let still = |n: usize| vec![0u8; n * 32];
    let speech = |s: &str| fs::read(made(dir, s)).unwrap()[44..].to_vec();
    let wake = |name: &'static str, parts: &[Vec<u8>]| {
        let file = dir.join(format!("wake-{}.wav", now()));
        wrap(&file, &parts.concat());
        (bench(dir, "wake", |c, r| {
            (c.wake, c.name) = (true, name.into());
            r.wake_wav = Some(file.clone());
        }), length(&file))
    };
    // Other talk does not wake it; its name does, and what comes in the same breath is not lost.
    let (b, _) = wake("Deep Dive", &[still(1500), speech("I will be late for dinner tonight."), still(900), speech("The deep blue sea is cold."), still(900), speech("Deep dive.")]);
    let start = Instant::now();
    let (at, e) = b.next(ms(20_000)).expect("it never woke");
    assert_eq!(e, Event::Woken);
    println!("  woken {:.1} s after the start", (at - start).as_secs_f64());
    b.voice.listen_to(&made(dir, "open notepad"));
    b.state(State::Listening);
    std::thread::sleep(length(&made(dir, "open notepad")));
    b.voice.listen(false);
    let (_, text, _) = b.heard();
    println!("  then heard: {text}");
    assert_eq!(text.to_lowercase(), "open notepad", "its own name is not part of the request");
    // All in one breath, as people do: nothing is lost, and it is told that somebody has spoken already.
    let (b, _) = wake("Deep Dive", &[still(1500), speech("Deep dive, open notepad and type hello."), still(3000)]);
    assert_eq!(b.next(ms(9000)).expect("it never woke").1, Event::Woken);
    let quiet = dir.join("quiet.wav");
    wrap(&quiet, &still(4000));
    b.voice.listen_to(&quiet);
    b.state(State::Listening);
    let (start, mut loud) = (Instant::now(), 0);
    while start.elapsed() < ms(1500) {
        if let Ok((_, Event::Loudness { level })) = b.events.recv_timeout(ms(100)) {
            loud += (level > 0.3) as u32;
        }
    }
    b.voice.listen(false);
    let (_, text, _) = b.heard();
    println!("  in one breath: {text}; {loud} loud moments were passed on");
    // A comma where the speaker pauses is right as well.
    assert_eq!(text.to_lowercase().replace(',', ""), "open notepad and type hello");
    assert!(loud >= 10);
    // The words before and after are somebody else's.
    let (b, long) = wake("Jarvis", &[still(1000), speech("I read a book about Travis and his service."), still(900), speech("Deep dive."), still(900)]);
    assert_eq!(b.next(long + ms(3000)), None);
    let helper = Process::open(b.voice.helper_pid());
    let (work, wall) = (helper.cpu(), Instant::now());
    std::thread::sleep(ms(3000));
    let (idle, big) = ((helper.cpu() - work).as_secs_f64() / wall.elapsed().as_secs_f64() * 100.0, helper.memory());
    println!("  waiting in a quiet room: {idle:.1}% of one core, {:.0} MB", big.0);
    assert!(idle < 5.0);
}

/// The text grows while the person talks, all of it before the final one, and that is the same as without this.
fn words_appear_while_talking(dir: &Path) {
    let said = "Write a short message to my brother, tell him that the train arrives at nine, and ask him to bring the blue umbrella.";
    let file = made(dir, said);
    let mut finals = Vec::new();
    for live in [false, true] {
        let b = bench(dir, "live", |_, r| r.live = live).named();
        b.say(&made(dir, "scroll down")); // so that the model is loaded
        b.live.borrow_mut().clear();
        let helper = Process::open(b.voice.helper_pid());
        let (work, start) = (helper.cpu(), Instant::now());
        let (text, sure, took) = b.say(&file);
        let cost = (helper.cpu() - work).as_secs_f64() / length(&file).as_secs_f64();
        assert!(b.next(ms(800)).is_none());
        let live_words = b.live.take();
        println!("  live words {live}: text {} ms after release, {:.2} s of processor time per second of speech, {:.0} MB", took.as_millis(), cost, helper.memory().0);
        for (at, t) in &live_words {
            println!("    {:5} ms: {t}", (*at - start).as_millis());
        }
        if live {
            let sizes: Vec<usize> = live_words.iter().map(|l| l.1.len()).collect();
            assert!(sizes.len() >= 4 && sizes.windows(2).filter(|w| w[1] > w[0]).count() * 4 >= (sizes.len() - 1) * 3, "{sizes:?}");
            assert!(live_words[0].0 - start < ms(2500));
            assert!(live_words.last().unwrap().0 - start < length(&file) + ms(100), "after the release");
        } else {
            assert!(live_words.is_empty());
        }
        finals.push((text, sure));
    }
    assert_eq!(finals[0], finals[1]);
}

/// The key comes up in the middle of a look, at its very start or between two: the final text comes just as soon.
fn letting_go_at_any_moment(dir: &Path) {
    let file = made(dir, "Write a short message to my brother, tell him that the train arrives at nine, and ask him to bring the blue umbrella.");
    let mut times: [Vec<u128>; 2] = Default::default();
    let both = [false, true].map(|live| {
        let b = bench(dir, &format!("moments-{live}"), |_, r| r.live = live).named();
        b.say(&made(dir, "scroll down"));
        b.live.borrow_mut().clear();
        b
    });
    // In turns, so that whatever else the computer does is the same for both.
    for hold in (500..2700).step_by(200) {
        for (b, times) in both.iter().zip(&mut times) {
            b.voice.listen_to(&file);
            b.state(State::Listening);
            std::thread::sleep(ms(hold));
            let released = Instant::now();
            b.voice.listen(false);
            let ready = b.state(State::Ready);
            assert!(matches!(b.next(ms(1000)).unwrap().1, Event::Heard { .. } | Event::Note { .. }));
            assert!(b.live.take().iter().all(|l| l.0 < ready));
            times.push((ready - released).as_millis());
        }
    }
    println!("  release to text, without live words {:?}\n  with {:?}", times[0], times[1]);
    let sum = |t: &[u128]| t.iter().sum::<u128>() / t.len() as u128;
    println!("  on average {} and {} ms", sum(&times[0]), sum(&times[1]));
    assert!(sum(&times[1]) < sum(&times[0]) + 100, "the final text comes later");
}

/// Many short requests, or the recordings in DEEPDIVE_CLIPS: with and without live words the same is heard.
fn live_words_change_nothing(dir: &Path) {
    let mut files: Vec<PathBuf> = match std::env::var("DEEPDIVE_CLIPS") {
        Ok(d) => fs::read_dir(Path::new(&d).join("wav")).unwrap().map(|f| f.unwrap().path()).collect(),
        Err(_) => SAID.iter().map(|s| made(dir, s)).collect(),
    };
    files.sort();
    let part = files.len().div_ceil(4).max(10);
    let rows: Vec<_> = std::thread::scope(|s| {
        let all: Vec<_> = files.chunks(part).enumerate().map(|(i, files)| s.spawn(move || {
            let (with, without) = (bench(dir, &format!("with{i}"), |_, _| {}).named(), bench(dir, &format!("without{i}"), |_, r| r.live = false).named());
            files.iter().map(|f| {
                let heard = |b: &Bench| {
                    b.voice.listen_to(f);
                    b.state(State::Listening);
                    std::thread::sleep(length(f));
                    let released = Instant::now();
                    b.voice.listen(false);
                    let ready = b.state(State::Ready);
                    let got = b.next(ms(1000)).expect("neither words nor a problem").1;
                    let late = b.live.take().iter().filter(|l| l.0 > ready).count();
                    (got, ready - released, late)
                };
                (f.clone(), heard(&without), heard(&with))
            }).collect::<Vec<_>>()
        })).collect();
        all.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    let mut times: [Vec<Duration>; 2] = Default::default();
    let mut other = 0;
    for (f, a, b) in &rows {
        times[0].push(a.1);
        times[1].push(b.1);
        assert_eq!(b.2, 0, "live words after the end");
        // The key comes up a slice of silence earlier or later from run to run, which moves the confidence by about 0.01.
        let same = match (&a.0, &b.0) {
            (Event::Heard { text: t, confidence: c }, Event::Heard { text: u, confidence: d }) => t == u && (c - d).abs() < 0.03,
            (a, b) => a == b,
        };
        if !same {
            other += 1;
            println!("  {}: {:?} became {:?}", f.display(), a.0, b.0);
        }
    }
    times.iter_mut().for_each(|t| t.sort());
    let show = |t: &[Duration]| format!("middle {} ms, worst {} ms", t[t.len() / 2].as_millis(), t[t.len() - 1].as_millis());
    println!("  {} recordings, {other} heard otherwise; release to text without: {}; with: {}", rows.len(), show(&times[0]), show(&times[1]));
    assert_eq!(other, 0);
}

/// Holding the key without a word is not worth any work, however long.
fn silence_costs_nothing(dir: &Path) {
    let b = bench(dir, "nothing", |_, _| {}).named();
    b.say(&made(dir, "scroll down"));
    b.live.borrow_mut().clear();
    let mut n = 1u32;
    let hiss: Vec<u8> = (0..16_000 * 5)
        .flat_map(|_| {
            n = n.wrapping_mul(1664525).wrapping_add(1013904223);
            ((n >> 16) as i16 / 200).to_le_bytes()
        })
        .collect();
    for (what, sound) in [("silence", vec![0; hiss.len()]), ("hiss", hiss)] {
        let file = dir.join("nothing.wav");
        wrap(&file, &sound);
        let helper = Process::open(b.voice.helper_pid());
        b.voice.listen_to(&file);
        b.state(State::Listening);
        let work = helper.cpu();
        std::thread::sleep(ms(4800));
        let cost = helper.cpu() - work;
        println!("  {what}: {} ms of processor time in 4.8 s", cost.as_millis());
        assert!(cost < ms(200));
        b.voice.listen(false);
        b.state(State::Ready);
        assert_eq!(b.problem(), "Nothing was heard.");
        assert!(b.live.borrow().is_empty());
    }
}

/// Later looks cost no more than earlier ones, and what was said first stays.
fn long_talk_stays_cheap(dir: &Path) {
    let parts = ["The first thing is a letter to the bank about the lost card.", "Then the garden needs water, because it has not rained for a week.", "After that somebody has to call the school about the trip.",
        "The car should be washed before the weekend.", "And please find a present for my sister, who likes old books.", "The very last thing is dinner with the neighbours."];
    let file = made(dir, &parts.join(" "));
    let run = |live| {
        let b = bench(dir, "cheap", |_, r| r.live = live);
        b.say(&made(dir, "scroll down"));
        b.live.borrow_mut().clear();
        let helper = Process::open(b.voice.helper_pid());
        let (work, start) = (helper.cpu(), Instant::now());
        let (text, _, took) = b.say(&file);
        println!("  live words {live}: {:.0} s of talk, text {} ms after release, {:.2} s of processor time per second", length(&file).as_secs_f64(), took.as_millis(), (helper.cpu() - work).as_secs_f64() / length(&file).as_secs_f64());
        (text, start, b.live.take())
    };
    let ((plain, ..), (text, start, live)) = (run(false), run(true));
    assert_eq!(plain, text);
    let gaps: Vec<u128> = live.windows(2).map(|w| (w[1].0 - w[0].0).as_millis()).collect();
    println!("  first words {} ms after the start, then every (ms) {gaps:?}\n  last: {}", (live[0].0 - start).as_millis(), live.last().unwrap().1);
    let last = live.last().unwrap().1.to_lowercase();
    assert!(["bank", "garden", "school", "weekend", "sister"].iter().all(|w| last.contains(w)), "{last}");
}

/// Tries out a name with a recording. Gives what was reported, without the end, and how long it took.
fn tried(b: &Bench, name: &str) -> (Vec<(String, bool)>, Duration) {
    let start = Instant::now();
    b.voice.try_name(Some(name));
    let mut out = Vec::new();
    loop {
        match b.next(ms(25_000)).expect("the try never ended").1 {
            Event::NameHeard { text, ok: false } if text.is_empty() => return (out, start.elapsed()),
            Event::NameHeard { text, ok } => out.push((text, ok)),
            other => panic!("while trying: {other:?}"),
        }
    }
}

fn the_name_can_be_tried(dir: &Path) {
    let still = |n: usize| vec![0u8; n * 32];
    let speech = |s: &str| fs::read(made(dir, s)).unwrap()[44..].to_vec();
    let file = dir.join("try.wav");
    wrap(&file, &[still(1000), speech("Deep dive."), still(900), speech("I will be late for dinner tonight."), still(900), speech("Hey deep dive.")].concat());
    // Waking is off and no helper is there.
    let b = bench(dir, "try", |_, r| r.wake_wav = Some(file.clone()));
    let (heard, took) = tried(&b, "Deep Dive");
    println!("  {heard:?}, over after {:.1} s", took.as_secs_f64());
    assert_eq!(heard.iter().map(|h| h.1).collect::<Vec<_>>(), [true, false, true]);
    assert!(heard.iter().all(|h| !h.0.is_empty() && h.0.chars().count() <= 60) && (ms(19_500)..ms(23_000)).contains(&took));
    assert_eq!(b.next(ms(500)), None, "it is over once");
    // Stopped by hand, and by real listening, and by nobody when there is nothing to stop.
    b.voice.try_name(None);
    b.voice.try_name(Some("Deep Dive"));
    std::thread::sleep(ms(300));
    b.voice.try_name(None);
    let over = Event::NameHeard { text: String::new(), ok: false };
    assert_eq!(b.next(ms(500)).unwrap().1, over);
    assert_eq!(b.next(ms(2500)), None);
    b.voice.try_name(Some("Deep Dive"));
    std::thread::sleep(ms(300));
    b.voice.listen_to(&made(dir, "scroll down"));
    assert_eq!(b.next(ms(500)).unwrap().1, over);
    b.state(State::Listening);
    std::thread::sleep(length(&made(dir, "scroll down")));
    b.voice.listen(false);
    assert_eq!(small(&b.heard().1), "scroll down");
    // Another name takes over without an end in between; a crash is an end too.
    b.voice.try_name(Some("Jarvis"));
    std::thread::sleep(ms(200));
    b.voice.try_name(Some("Deep Dive"));
    assert!(matches!(b.next(ms(5000)).unwrap().1, Event::NameHeard { ok: true, .. }));
    Process::open(b.voice.helper_pid()).kill();
    let killed = Instant::now();
    assert_eq!(b.next(ms(10_000)).unwrap().1, over);
    println!("  {} ms after a crash it was over", killed.elapsed().as_millis());
    assert!(b.problem().contains("stopped unexpectedly"));
    b.state(State::Ready);
    // Without a microphone it says so and is over.
    let b = bench(dir, "try-closed", |_, _| {});
    b.voice.try_name(Some("Deep Dive"));
    assert!(b.problem().contains("microphone is switched off"));
    assert_eq!(b.next(ms(500)).unwrap().1, over);
}

/// While the name is tried nothing is woken, and afterwards it wakes again.
fn a_try_wakes_nothing(dir: &Path) {
    let file = dir.join("try-wake.wav");
    wrap(&file, &[vec![0u8; 64_000], fs::read(made(dir, "Deep dive.")).unwrap()[44..].to_vec(), vec![0; 32_000]].concat());
    let b = bench(dir, "try-wake", |c, r| {
        (c.wake, c.name) = (true, "Deep Dive".into());
        r.wake_wav = Some(file.clone());
    });
    std::thread::sleep(ms(500)); // the watcher is at work
    b.voice.try_name(Some("Deep Dive"));
    assert!(matches!(b.next(ms(8000)).unwrap().1, Event::NameHeard { ok: true, .. }));
    assert_eq!(b.next(ms(1500)), None);
    b.voice.try_name(None);
    assert!(matches!(b.next(ms(500)).unwrap().1, Event::NameHeard { ok: false, .. }));
    let start = Instant::now();
    assert_eq!(b.next(ms(8000)).expect("it no longer wakes").1, Event::Woken);
    println!("  woken again {:.1} s after the try", start.elapsed().as_secs_f64());
}

/// A short name in several voices: how it is written, and that it counts once that has been taught.
fn a_short_name_can_be_taught(dir: &Path) {
    let mut sounds = vec![("windows", "", fs::read(made(dir, "Qwen.")).unwrap()[44..].to_vec()), ("windows", "hey ", fs::read(made(dir, "Hey Qwen.")).unwrap()[44..].to_vec())];
    if deepdive_voice::has_kitten() {
        let who = ["grace", "serena", "iris", "martha", "eleanor", "edith"];
        let lines: Vec<_> = who.iter().flat_map(|w| [(*w, "Qwen.", 1.0), (*w, "Hey Qwen.", 1.0)]).collect();
        let made = deepdive_voice::kitten_says(&lines).unwrap();
        sounds.extend(lines.iter().zip(&made).map(|(l, s)| (l.0, if l.1.starts_with("Hey") { "hey " } else { "" }, slower(s))));
    }
    let mut heard = Vec::new();
    for group in sounds.chunks(7) {
        let file = dir.join("qwen.wav");
        wrap(&file, &group.iter().fold(vec![0u8; 32_000], |all, s| [all, s.2.clone(), vec![0; 28_800]].concat()));
        let b = bench(dir, "qwen", |_, r| r.wake_wav = Some(file.clone()));
        let (texts, _) = tried(&b, "qwen");
        println!("  {} said it, {} were heard:", group.iter().map(|g| format!("{}{}", g.1, g.0)).collect::<Vec<_>>().join(", "), texts.len());
        texts.iter().for_each(|t| println!("    {:?} {}", t.0, if t.1 { "wakes" } else { "does not wake" }));
        heard.extend(texts);
    }
    let Some(wrong) = heard.iter().find(|h| !h.1).map(|h| h.0.clone()) else { return println!("  every one was understood") };
    // The person says "that was me" to one of them.
    let file = dir.join("taught.wav");
    let one = &sounds[heard.iter().position(|h| h.0 == wrong).unwrap()].2;
    wrap(&file, &[vec![0u8; 32_000], one.clone(), vec![0; 48_000]].concat());
    let b = bench(dir, "taught", |c, r| {
        (c.wake, c.name, c.sounds) = (true, "qwen".into(), vec![wrong.clone()]);
        r.wake_wav = Some(file.clone());
    });
    assert_eq!(b.next(ms(9000)).expect("it was not taught").1, Event::Woken);
    println!("  with {wrong:?} taught it wakes");
}

/// The log tells what happened and how long it took, but neither passwords nor other people's words.
fn the_log_keeps_secrets(dir: &Path) {
    let file = dir.join("talk.wav");
    wrap(&file, &[vec![0u8; 32_000], fs::read(made(dir, "The deep blue sea is cold.")).unwrap()[44..].to_vec(), vec![0; 32_000]].concat());
    let b = bench(dir, "log", |c, r| {
        (c.wake, r.log) = (true, true);
        r.wake_wav = Some(file.clone());
    }).named();
    assert_eq!(b.next(length(&file) + ms(1500)), None);
    assert_eq!(small(&b.say(&made(dir, "type hello world")).0), "type hello world");
    drop(b);
    let log: String = fs::read_dir(dir.join("logs")).unwrap().map(|f| fs::read_to_string(f.unwrap().path()).unwrap()).collect();
    log.lines().for_each(|l| println!("  {l}"));
    let low = log.to_lowercase();
    for want in ["helper started", "speech model loaded", "waiting for the name", "not the name", "listening", "let go", "recorded", "so far", "heard, ", "type [", "helper ends"] {
        assert!(low.contains(want), "{want}");
    }
    assert!(["hello", "world", "blue", "sea", "cold"].iter().all(|w| !low.contains(w)));
}

fn survives_a_crash(dir: &Path) {
    let b = bench(dir, "crash", |_, _| {}).named();
    let file = made(dir, "select save draft");
    b.voice.listen_to(&file);
    b.state(State::Listening);
    let first = b.voice.helper_pid();
    Process::open(first).kill();
    assert!(b.problem().contains("stopped unexpectedly"));
    b.state(State::Ready);
    b.voice.listen(false); // the person lets go of a key that no longer does anything
    // The names were given only once, before the crash.
    assert_eq!(small(&b.say(&file).0), "select Save draft");
    let second = b.voice.helper_pid();
    assert_ne!(first, second);
    // A crash while nothing is going on is nobody's business.
    Process::open(second).kill();
    assert!(b.next(ms(300)).is_none());
    assert_eq!(b.voice.helper_pid(), 0);
    let start = Instant::now();
    b.voice.listen_to(&file);
    let up = b.state(State::Listening) - start;
    println!("  recording again {} ms after a restart", up.as_millis());
}

fn leaves_when_idle(dir: &Path) {
    let b = bench(dir, "idle", |_, r| r.warm = ms(1000)).named();
    assert_eq!(b.voice.helper_pid(), 0, "names alone must not start the helper");
    let file = made(dir, "scroll down");
    b.voice.listen_to(&file);
    b.state(State::Listening);
    std::thread::sleep(ms(2500));
    let pid = b.voice.helper_pid();
    assert_ne!(pid, 0, "it must not leave while someone is talking");
    let helper = Process::open(pid);
    b.voice.listen(false);
    assert_eq!(small(&b.heard().1), "scroll down");
    let start = Instant::now();
    // Moving between windows all the while must not keep it.
    while !helper.gone_within(ms(150)) {
        b.voice.prepare(&[format!("Window {}", start.elapsed().as_millis())], &[]);
        assert!(start.elapsed() < ms(3000), "it never left");
    }
    b.voice.prepare(&list(NAMES), &list(APPS));
    println!("  gone {} ms after the last use, with 1000 ms allowed", start.elapsed().as_millis());
    assert!(start.elapsed() > ms(700));
    assert!(b.next(ms(200)).is_none());
    assert_eq!(small(&b.say(&file).0), "scroll down");
}

fn dies_with_its_parent(_: &Path) {
    let mut parent = Command::new(std::env::current_exe().unwrap()).arg("parent").stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    BufReader::new(parent.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let helper = Process::open(line.trim().parse().unwrap());
    assert!(!helper.gone_within(ms(300)));
    parent.kill().unwrap();
    parent.wait().unwrap();
    let _ = fs::remove_dir_all(std::env::temp_dir().join(format!("deepdive-voice-parent-{}", parent.id())));
    assert!(helper.gone_within(ms(2000)));
}

/// The process that `dies_with_its_parent` kills.
fn parent() {
    let dir = std::env::temp_dir().join(format!("deepdive-voice-parent-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let b = bench(&dir, "parent", |c, _| c.talk_back = false);
    let still = dir.join("still.wav");
    wrap(&still, &[0; 3200]);
    b.voice.listen_to(&still);
    b.state(State::Listening);
    // The job ends the helper even if it is stuck and does not notice that its input closed.
    println!("{}", if b.voice.helper_is_tied() { b.voice.helper_pid() } else { 0 });
    std::thread::sleep(ms(20_000));
}

fn talks(dir: &Path) {
    let b = bench(dir, "talk", |_, _| {}).named();
    let start = Instant::now();
    b.voice.speak("Click **bold**. Scroll\u{202e} down.\nOpen notepad.", Tone::Plain);
    let speaking = b.state(State::Speaking);
    b.state(State::Ready);
    let (total, played) = (speaking.elapsed(), b.played());
    let gap = played.windows(2).map(|w| w[1] - w[0]).max().unwrap();
    println!("  cold start to speaking {} ms, spoke for {} ms, longest gap {gap} ms", (speaking - start).as_millis(), total.as_millis());
    assert!(gap < 60, "the next sentence was not ready in time");
    assert!(total.as_millis() as usize + 200 >= played.len() * 20, "ready before the end");
    let again = Instant::now();
    b.voice.speak("Again.", Tone::Plain);
    println!("  warm start to speaking {} ms", (b.state(State::Speaking) - again).as_millis());
    b.state(State::Ready);
    // What came out is understood by the recogniser, in the right order.
    let samples = fs::read(b.log.with_extension("pcm")).unwrap();
    let file = dir.join("spoken.wav");
    wrap(&file, &samples[..samples.len().min(played.len() * 640)]);
    let text = b.say(&file).0;
    println!("  heard back: {text}");
    assert_eq!(text.to_lowercase(), "click bold, scroll down, open notepad");
    let m = Process::open(b.voice.helper_pid()).memory();
    println!("  helper with recogniser and voice loaded: {:.1} / {:.1} MB", m.0, m.1);
}

fn talks_while_the_answer_arrives(dir: &Path) {
    let b = bench(dir, "pieces", |_, _| {}).named();
    let mut answer = Sentences::default();
    for piece in ["Click bo", "ld. Scr", "oll do", "wn. Open note", "pad"] {
        answer.push(piece).iter().for_each(|s| b.voice.speak(s, Tone::Plain));
        std::thread::sleep(ms(60));
    }
    answer.finish().iter().for_each(|s| b.voice.speak(s, Tone::Plain));
    b.state(State::Speaking);
    b.state(State::Ready);
    let file = dir.join("pieces.wav");
    wrap(&file, &fs::read(b.log.with_extension("pcm")).unwrap());
    let text = b.say(&file).0;
    println!("  heard back: {text}");
    assert_eq!(text.to_lowercase(), "click bold, scroll down, open notepad");
}

const LONG: &str = "This is a long sentence that goes on for quite a while so that it can be stopped in the middle. And here is another \
                    one that must never be spoken. And a third one that must never be spoken either.";

/// 24000 samples a second to 16000, for the recogniser.
fn slower(samples: &[u8]) -> Vec<u8> {
    let s: Vec<f32> = samples.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32).collect();
    // A windowed sinc that ends at 7.6 kHz, because what lies above 8 would come back as noise.
    let (cut, wide) = (7600.0 / 12000.0, 48i64);
    let near = |x: f32| {
        let bell = 0.5 + 0.5 * (x / wide as f32 * std::f32::consts::PI).cos();
        let y = std::f32::consts::PI * cut * x;
        bell * if y.abs() < 1e-4 { cut } else { cut * y.sin() / y }
    };
    let one = |i: usize| {
        let at = i as f32 * 1.5;
        let mid = at.floor() as i64;
        let sum: f32 = (mid - wide + 1..mid + wide).filter_map(|k| Some(s.get(usize::try_from(k).ok()?)? * near(k as f32 - at))).sum();
        (sum.clamp(-32768.0, 32767.0) as i16).to_le_bytes()
    };
    (0..s.len() * 2 / 3).flat_map(one).collect()
}

/// One helper, four moods and so four women, one after the other.
fn women_with_moods(dir: &Path) {
    if !deepdive_voice::has_kitten() {
        return println!("  skipped: the voices are not here");
    }
    let b = bench(dir, "moods", |c, _| c.speaker = "moods".into()).named();
    // As when a job starts: the voice gets ready without a word, so that the first one comes soon.
    b.voice.warm_up();
    assert!(b.next(ms(2500)).is_none(), "getting ready is not talking");
    let start = Instant::now();
    b.voice.speak("I searched for the live status of the train.", Tone::Plain);
    b.voice.speak("Shall I close the document and save the changes first?", Tone::Asking);
    b.voice.speak("The page is open now.", Tone::Glad);
    let speaking = b.state(State::Speaking);
    b.state(State::Ready);
    let played = b.played();
    let gap = played.windows(2).map(|w| w[1] - w[0]).max().unwrap();
    println!("  after getting ready, speaking within {} ms, longest gap {gap} ms", (speaking - start).as_millis());
    // Exactly these women at exactly this pace, with nothing lost between them and the speakers.
    let samples = fs::read(b.log.with_extension("pcm")).unwrap();
    let parts = [
        ("grace", "I searched for the live status of the train.", 1.0),
        ("iris", "Shall I close the document and save the changes first?", 1.0),
        ("martha", "The page is open now.", 1.06),
    ];
    let want = deepdive_voice::kitten_says(&parts).unwrap();
    println!("  seconds each: {:?}", want.iter().map(|w| w.len() / 4800).map(|t| t as f32 / 10.0).collect::<Vec<_>>());
    assert!(want.iter().all(|w| w.len() > 48000), "too short to be speech");
    // The model itself varies by a few samples from run to run.
    let (played, expected) = (samples.len(), want.concat().len());
    assert!(played.abs_diff(expected) < 2000, "{played} bytes played, {expected} expected");
    let (p, again) = (Process::open(b.voice.helper_pid()), Instant::now());
    let cpu = p.cpu();
    b.voice.speak("I searched Google for the live status of train 12533, and the page is open now.", Tone::Sorry);
    let speaking = b.state(State::Speaking);
    b.state(State::Ready);
    let m = p.memory();
    println!("  warm start to speaking {} ms, helper {:.0} / {:.0} MB, processor {:.0}% of one core while talking", (speaking - again).as_millis(), m.0, m.1, (p.cpu() - cpu).as_secs_f64() / again.elapsed().as_secs_f64() * 100.0);
    // Letters she cannot read go to Windows' voice, at its own rate, and nothing breaks.
    b.voice.speak("Open \u{92e}\u{94c}\u{938}\u{92e} \u{915}\u{948}\u{938}\u{93e}.", Tone::Plain);
    b.voice.speak("Done.", Tone::Glad);
    b.state(State::Speaking);
    std::thread::sleep(ms(100));
    let at = now();
    b.voice.hush();
    b.state(State::Ready);
    std::thread::sleep(ms(300));
    assert!(b.played().last().unwrap().saturating_sub(at) < 100, "hushing takes too long");
    assert!(gap < 700, "too long a pause between sentences");
}

/// Run by name only: Windows' recogniser guesses from what it hears whether a man or a woman is talking, and keeps that in the
/// profile of whoever runs this, after which it understands the others less well. So it must start without a guess.
fn women_are_understood(dir: &Path) {
    if !deepdive_voice::has_kitten() {
        return println!("  skipped: the voices are not here");
    }
    let said = [
        "I searched for the live status of the train, and the page is open now.",
        "I could not find that button in the window. Please try again.",
        "Shall I close the document and save the changes first?",
    ];
    let who = ["grace", "serena", "iris", "martha", "eleanor", "edith", "windows"];
    let lines: Vec<_> = who[..6].iter().flat_map(|w| said.iter().map(move |s| (*w, *s, 1.0))).collect();
    let mut sounds: Vec<Vec<u8>> = deepdive_voice::kitten_says(&lines).unwrap().iter().map(|s| slower(s)).collect();
    sounds.extend(said.iter().map(|s| fs::read(made(dir, s)).unwrap()[44..].to_vec()));
    let b = bench(dir, "understood", |_, _| {});
    let words = |t: &str| t.to_lowercase().split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).map(String::from).collect::<Vec<_>>();
    let mut right = Vec::new();
    for (w, sounds) in who.iter().zip(sounds.chunks(said.len())) {
        let (mut hits, mut all, mut text) = (0, 0, Vec::new());
        for (say, s) in said.iter().zip(sounds) {
            let file = dir.join("one.wav");
            wrap(&file, &[vec![0; 9600], s.clone()].concat());
            b.voice.listen_to(&file);
            b.state(State::Listening);
            std::thread::sleep(length(&file));
            b.voice.listen(false);
            b.state(State::Ready);
            let heard = match b.next(ms(3000)) {
                Some((_, Event::Heard { text, .. })) => text,
                _ => String::new(),
            };
            let mut left = words(&heard);
            all += words(say).len();
            hits += words(say).iter().filter(|w| left.iter().position(|l| l == *w).map(|n| left.remove(n)).is_some()).count();
            text.push(heard);
        }
        let loud = |s: &[u8]| (s.chunks_exact(2).map(|b| (i16::from_le_bytes([b[0], b[1]]) as f64).powi(2)).sum::<f64>() / (s.len() / 2) as f64).sqrt();
        println!("  {w:8} {hits} of {all} words, loudness {:.0}: {}", loud(&sounds.concat()), text.join(" / "));
        right.push(hits * 100 / all);
    }
    assert!(right[..6].iter().sum::<usize>() / 6 >= 70, "{right:?}");
}

fn hushes_quickly(dir: &Path) {
    let b = bench(dir, "hush", |_, _| {});
    let mut worst = 0;
    for wait in [40, 333, 700, 1200, 2050] {
        b.voice.speak(LONG, Tone::Plain);
        b.state(State::Speaking);
        std::thread::sleep(ms(wait));
        let at = now();
        b.voice.hush();
        b.state(State::Ready);
        std::thread::sleep(ms(300));
        let after = b.played().last().unwrap().saturating_sub(at);
        println!("  hush after {wait} ms: last sound {after} ms later");
        worst = worst.max(after);
    }
    assert!(worst < 100, "{worst} ms");
    // Hushed before it began: nothing is said at all.
    let count = b.played().len();
    b.voice.speak(LONG, Tone::Plain);
    b.voice.hush();
    std::thread::sleep(ms(500));
    println!("  hush straight after speak: {} ms were spoken", (b.played().len() - count) * 20);
    assert!(b.played().len() - count < 5);
}

fn never_hears_itself(dir: &Path) {
    let b = bench(dir, "self", |_, _| {}).named();
    b.voice.speak(LONG, Tone::Plain);
    b.state(State::Speaking);
    std::thread::sleep(ms(400));
    let file = made(dir, "scroll down");
    b.voice.listen_to(&file);
    b.state(State::Listening);
    let quiet = now();
    b.voice.speak("This must not be said while the person is talking.", Tone::Plain);
    std::thread::sleep(length(&file));
    b.voice.listen(false);
    assert_eq!(small(&b.heard().1), "scroll down");
    // The device was told to be silent before the microphone opened, and got nothing afterwards.
    let log = fs::read_to_string(&b.log).unwrap();
    let last = log.lines().last().unwrap();
    println!("  last word to the speakers: {last}; listening since {quiet}");
    let (at, what) = last.split_once(' ').unwrap();
    assert!(what == "stop" && at.parse::<u128>().unwrap() <= quiet);
    assert!(b.next(ms(300)).is_none());
}

fn talk_back_can_be_off(dir: &Path) {
    let b = bench(dir, "off", |c, _| c.talk_back = false);
    b.voice.speak("Hello.", Tone::Plain);
    b.voice.hush();
    assert!(b.next(ms(400)).is_none());
    assert_eq!(b.voice.helper_pid(), 0);
}

fn missing_languages_are_explained(dir: &Path) {
    // Swahili has never had a Windows speech recogniser.
    let b = bench(dir, "language", |c, _| c.language = "sw-KE".into());
    b.voice.listen_to(&made(dir, "scroll down"));
    let why = b.problem();
    println!("  {why}");
    assert!(why.contains("sw-KE") && why.contains("en-US") && why.contains("Settings"));
    b.state(State::Ready);
    b.voice.listen(false);
    b.voice.speak("Habari.", Tone::Plain);
    let why = b.problem();
    println!("  {why}");
    assert!(why.contains("no voice for sw-KE"));
    b.state(State::Ready);
    let b = bench(dir, "nonsense", |c, _| c.language = "not a language".into());
    b.voice.listen_to(&made(dir, "scroll down"));
    assert!(b.problem().contains("not a language name"));
}

fn devices_stay_closed(dir: &Path) {
    let b = bench(dir, "closed", |_, r| r.out = Out::Speakers);
    b.voice.listen(true);
    assert!(b.problem().contains("microphone is switched off"));
    b.voice.listen(false);
    b.state(State::Ready);
    assert_eq!(b.problem(), "Nothing was heard.");
    b.voice.speak("Hello.", Tone::Plain);
    assert!(b.problem().contains("speakers are switched off"));
    b.state(State::Ready);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("voice-helper") => std::process::exit(deepdive_voice::helper()),
        Some("parent") => return parent(),
        _ => {}
    }
    let dir = std::env::temp_dir().join(format!("deepdive-voice-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    std::env::set_var("DEEPDIVE_HOME", &dir);
    let tests: &[(&str, fn(&Path))] = &[
        ("hears_commands", hears_commands),
        ("released_with_the_last_sound", released_with_the_last_sound),
        ("waits_for_release", waits_for_release),
        ("pressed_again_at_once", pressed_again_at_once),
        ("names_may_come_late", names_may_come_late),
        ("silence_is_not_a_request", silence_is_not_a_request),
        ("hears_what_was_said_not_what_is_on_screen", hears_what_was_said_not_what_is_on_screen),
        ("long_talk_is_heard_to_the_end", long_talk_is_heard_to_the_end),
        ("wakes_at_its_name", wakes_at_its_name),
        ("words_appear_while_talking", words_appear_while_talking),
        ("letting_go_at_any_moment", letting_go_at_any_moment),
        ("live_words_change_nothing", live_words_change_nothing),
        ("silence_costs_nothing", silence_costs_nothing),
        ("long_talk_stays_cheap", long_talk_stays_cheap),
        ("the_name_can_be_tried", the_name_can_be_tried),
        ("a_try_wakes_nothing", a_try_wakes_nothing),
        ("a_short_name_can_be_taught", a_short_name_can_be_taught),
        ("the_log_keeps_secrets", the_log_keeps_secrets),
        ("survives_a_crash", survives_a_crash),
        ("leaves_when_idle", leaves_when_idle),
        ("dies_with_its_parent", dies_with_its_parent),
        ("talks", talks),
        ("talks_while_the_answer_arrives", talks_while_the_answer_arrives),
        ("women_with_moods", women_with_moods),
        ("women_are_understood", women_are_understood),
        ("hushes_quickly", hushes_quickly),
        ("never_hears_itself", never_hears_itself),
        ("talk_back_can_be_off", talk_back_can_be_off),
        ("missing_languages_are_explained", missing_languages_are_explained),
        ("devices_stay_closed", devices_stay_closed),
    ];
    let wanted: Vec<_> = args.iter().filter(|a| !a.starts_with('-')).collect();
    let mut failed = Vec::new();
    for (name, test) in tests.iter().filter(|(n, _)| wanted.is_empty() && *n != "women_are_understood" || wanted.iter().any(|w| n.contains(w.as_str()))) {
        println!("{name}");
        if std::panic::catch_unwind(|| test(&dir)).is_err() {
            failed.push(name);
            // With VOICE_LOG set the helper tells what it did.
            for f in fs::read_dir(dir.join("logs")).into_iter().flatten().flatten() {
                println!("{}", fs::read_to_string(f.path()).unwrap_or_default());
            }
        }
    }
    let _ = fs::remove_dir_all(&dir);
    println!("{}", if failed.is_empty() { "all passed".to_string() } else { format!("FAILED: {failed:?}") });
    std::process::exit(failed.len() as i32);
}
