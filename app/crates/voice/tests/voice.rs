//! Voice from end to end, through a real helper process, with computer-made speech from files.
//! The microphone and the speakers are never opened: every `Voice` here is built with a `Rig`, which forbids it.

use deepdive_types::{config, Event, State, Tone};
use deepdive_voice::{speak_to_file, Out, Rig, Sentences, Voice};
use std::{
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
}

fn bench(dir: &Path, name: &str, change: impl FnOnce(&mut config::Voice, &mut Rig)) -> Bench {
    let log = dir.join(format!("{name}.log"));
    let mut config = config::Voice { talk_back: true, speaker: "windows".into(), ..Default::default() };
    let mut rig = Rig { out: Out::Pretend { log: log.clone() }, warm: ms(60_000) };
    change(&mut config, &mut rig);
    let (tx, events) = channel();
    let voice = Voice::rigged(&config, move |e| drop(tx.send((Instant::now(), e))), rig);
    Bench { voice, events, log }
}

impl Bench {
    fn named(self) -> Self {
        self.voice.prepare(&list(NAMES), &list(APPS));
        self
    }
    /// Skips loudness, which arrives all the time.
    fn next(&self, limit: Duration) -> Option<(Instant, Event)> {
        let end = Instant::now() + limit;
        loop {
            match self.events.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok((_, Event::Loudness { .. })) => {}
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
fn now() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis()
}
fn made(dir: &Path, text: &str) -> PathBuf {
    let file = dir.join(format!("{}.wav", text.replace(|c: char| !c.is_alphanumeric(), "_")));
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
            other => panic!("before release: {other:?}"),
        }
    }
    println!("  {:.1} loudness readings a second, loudest {loudest:.2}", levels as f64 / 3.0);
    assert!((50..=65).contains(&levels) && loudest > 0.5, "{levels}");
    b.voice.listen(false);
    assert_eq!(b.heard().1, "click Bold");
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
    assert_eq!(heard, ["click Bold", "scroll down"]);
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
    assert_eq!(text, "click the Dark theme");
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
    assert_eq!(b.say(&file).0, "select Save draft");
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
    assert_eq!(b.heard().1, "scroll down");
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
    assert_eq!(b.say(&file).0, "scroll down");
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
    assert_eq!(b.heard().1, "scroll down");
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
        }
    }
    let _ = fs::remove_dir_all(&dir);
    println!("{}", if failed.is_empty() { "all passed".to_string() } else { format!("FAILED: {failed:?}") });
    std::process::exit(failed.len() as i32);
}
