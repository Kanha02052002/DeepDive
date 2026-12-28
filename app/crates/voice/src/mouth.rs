//! Reads text aloud, with a KittenTTS voice if they are here and wanted, otherwise with Windows' own. One thread turns sentences into sound, another plays them, and one finished
//! sentence waits between the two, so the next is ready while the last still plays.
//!
//! Another voice fits in at `Voices::sound`: anything that turns one sentence into 16-bit, one-channel samples can
//! replace it, and queueing, stopping and silence while listening stay the same. OpenJarvis' speech server is such a
//! voice (text in, WAV out over local HTTP). It is not built in, because then DeepDive would depend on it.

use crate::{
    ear,
    helper::{com, log, problem, Out, Setup, Shared},
    kitten::{self, Kitten},
    player::{piece, Player, Pretend, Speakers},
    stream::{format, RATE, WAVE},
    words::sentences,
};
use deepdive_types::Tone;
use std::{
    path::Path,
    sync::{
        mpsc::{channel, sync_channel, Receiver, Sender, SyncSender},
        Arc,
    },
    thread,
    time::Instant,
};
use windows::Win32::{
    Foundation::HGLOBAL,
    Media::Speech::*,
    System::Com::{CoCreateInstance, IStream, StructuredStorage::CreateStreamOnHGlobal, CLSCTX_ALL, STREAM_SEEK_END, STREAM_SEEK_SET},
};
use windows_core::HSTRING;

type Win<T> = windows_core::Result<T>;

/// Turns sentences into sound. It is only ever given memory or a file to write to, never the speakers.
struct Reader(ISpVoice);

impl Reader {
    fn new(language: &str, rate: i32) -> Result<Self, String> {
        let make = || -> Win<Option<ISpVoice>> {
            unsafe {
                let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
                let Some(number) = ear::number(language) else { return Ok(None) };
                // The voice chosen in Windows' settings, if it speaks this language; otherwise any that does.
                let mut fits = Default::default();
                let _ = voice.GetVoice().and_then(|v| v.MatchesAttributes(&HSTRING::from(format!("Language={number:x}")), &mut fits));
                if !fits.as_bool() {
                    let Some(other) = ear::engines(SPCAT_VOICES, Some(number))?.into_iter().next() else { return Ok(None) };
                    voice.SetVoice(&other)?;
                }
                voice.SetRate(rate.clamp(-10, 10))?;
                Ok(Some(voice))
            }
        };
        match make() {
            Ok(Some(v)) => Ok(Self(v)),
            Ok(None) => Err(format!(
                "Windows has no voice for {language}. To add one, open Settings, Time & language, Speech, and choose Add voices."
            )),
            Err(e) => Err(format!("Windows' voice could not start: {}", e.message())),
        }
    }

    fn sound(&self, sentence: &str) -> Win<Vec<u8>> {
        unsafe {
            let memory: IStream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
            let out: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
            out.SetBaseStream(&memory, &WAVE, &format())?;
            self.read(sentence, &out)?;
            let mut size = 0;
            memory.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
            memory.Seek(0, STREAM_SEEK_SET, None)?;
            let (mut samples, mut got) = (vec![0; size as usize], 0);
            memory.Read(samples.as_mut_ptr() as _, size as u32, Some(&mut got)).ok()?;
            samples.truncate(got as usize & !1);
            Ok(samples)
        }
    }

    /// Never as XML: the text may come from a model or a web page, and speech XML can open files.
    unsafe fn read(&self, sentence: &str, out: &ISpStream) -> Win<()> {
        self.0.SetOutput(out, false)?;
        self.0.Speak(&HSTRING::from(sentence), SPF_IS_NOT_XML.0 as u32, None)
    }
}

/// Speech into a WAV file, for tests.
pub fn to_file(text: &str, file: &Path) -> Result<(), String> {
    com();
    let reader = Reader::new("en-US", 0)?;
    let write = || -> Win<()> {
        unsafe {
            let out: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
            out.BindToFile(&HSTRING::from(file), SPFM_CREATE_ALWAYS, Some(&WAVE), Some(&format()), 0)?;
            reader.read(text, &out)?;
            out.Close()
        }
    };
    write().map_err(|e| e.message())
}

/// Whichever voices the settings ask for, each started when first needed.
#[derive(Default)]
struct Voices {
    kitten: Option<Kitten>,
    /// Looked for once; after a failure Windows' voice does it all.
    looked: bool,
    windows: Option<Reader>,
}

impl Voices {
    fn load(&mut self, setup: &Setup) {
        if !std::mem::replace(&mut self.looked, true) && setup.speaker != "windows" && setup.language.starts_with("en") {
            if let Some(folder) = kitten::folder() {
                let began = Instant::now();
                match Kitten::open(&folder) {
                    Ok(k) => {
                        self.kitten = Some(k);
                        log("voice", format_args!("speaking model loaded in {} ms", began.elapsed().as_millis()));
                    }
                    Err(why) => problem(format!("The KittenTTS voice could not start, so Windows' voice is used: {why}")),
                }
            }
        }
    }

    fn sound(&mut self, setup: &Setup, sentence: &str, tone: Tone) -> Result<Sound, String> {
        self.load(setup);
        if let Some(k) = &self.kitten {
            let (who, pace) = kitten::cast(&setup.speaker, tone);
            // The usual setting is 1, which is the voice's own pace.
            match k.sound(sentence, who, pace * 1.05f32.powi(setup.rate.clamp(-10, 10) - 1)) {
                Ok(Some(samples)) => return Ok(Sound { rate: kitten::RATE, samples }),
                Ok(None) => {}
                Err(why) => {
                    self.kitten = None;
                    problem(format!("The KittenTTS voice stopped, so Windows' voice is used: {why}"));
                }
            }
        }
        if self.windows.is_none() {
            self.windows = Some(Reader::new(&setup.language, setup.rate)?);
        }
        self.windows.as_ref().unwrap().sound(sentence).map(|samples| Sound { rate: RATE, samples }).map_err(|e| {
            self.windows = None;
            format!("Windows' voice stopped: {}", e.message())
        })
    }
}

struct Sound {
    rate: u32,
    samples: Vec<u8>,
}

/// The number of the hush before it, so that old text can be told apart; then a sentence, or the end of one text.
type Part = (u64, Option<Sound>);
type Text = (u64, String, Tone);

/// Starts the threads that talk.
pub fn start(shared: Arc<Shared>) -> Sender<Text> {
    let (texts, to_read) = channel();
    let (parts, to_play) = sync_channel(1);
    let s = shared.clone();
    thread::spawn(move || {
        com();
        read_all(&s, &to_read, &parts);
    });
    thread::spawn(move || play_all(&shared, &to_play));
    texts
}

fn read_all(shared: &Shared, texts: &Receiver<Text>, parts: &SyncSender<Part>) {
    let mut voices = Voices::default();
    for (turn, text, tone) in texts {
        if text.is_empty() {
            voices.load(&shared.setup);
        }
        for sentence in sentences(&text) {
            if !shared.current(turn) {
                break;
            }
            match voices.sound(&shared.setup, &sentence, tone) {
                Ok(sound) => drop(parts.send((turn, Some(sound)))),
                Err(why) => {
                    shared.speech_failed(turn, &why);
                    break;
                }
            }
        }
        let _ = parts.send((turn, None));
    }
}

fn play_all(shared: &Shared, parts: &Receiver<Part>) {
    // Open only while talking, so that a change of headphones is noticed the next time.
    let (mut player, mut rate): (Option<Box<dyn Player>>, _) = (None, 0);
    for (turn, part) in parts {
        if let Some(sound) = part {
            if sound.rate != std::mem::replace(&mut rate, sound.rate) {
                if let Some(mut p) = player.take() {
                    p.finish();
                }
            }
            if let Err(why) = play(shared, &mut player, turn, &sound) {
                player = None;
                shared.speech_failed(turn, &format!("Windows could not play sound: {why}"));
            }
            continue;
        }
        if let (true, Some(p)) = (shared.last_text(turn), &mut player) {
            p.finish();
        }
        if shared.finished_speaking(turn) {
            player = None;
        }
    }
}

fn play(shared: &Shared, player: &mut Option<Box<dyn Player>>, turn: u64, sound: &Sound) -> Result<(), String> {
    if player.is_none() && shared.current(turn) {
        *player = Some(match &shared.setup.out {
            Out::Speakers if !shared.setup.devices => return Err("the speakers are switched off for this run".into()),
            Out::Speakers => Box::new(Speakers::open(sound.rate)?),
            Out::Pretend { log } => Box::new(Pretend::open(log).map_err(|e| e.to_string())?),
        });
    }
    for piece in sound.samples.chunks(piece(sound.rate)) {
        // Asked before every piece, which is what makes a stop quick.
        match player {
            Some(p) if shared.may_play(turn) => p.play(piece)?,
            _ => {
                if let Some(mut p) = player.take() {
                    p.stop();
                }
                shared.silent();
                break;
            }
        }
    }
    Ok(())
}
