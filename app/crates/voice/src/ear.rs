//! Turns one held-down talk key into text with the old offline recogniser that comes with Windows. It mishears a lot, so it is
//! only used for languages that `whisper` does not know, and when Whisper's files are not here.
//!
//! Only `SpInprocRecognizer` is used. The shared one would start Windows Speech Recognition and open the microphone.

use crate::{
    stream::{Reading, Sound},
    words::tidy,
};
use std::{
    ptr::null,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Globalization::{GetLocaleInfoEx, LCIDToLocaleName, LocaleNameToLCID, LOCALE_SENGLISHDISPLAYNAME},
    Media::Speech::*,
    System::{
        Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL},
        Threading::{CreateEventW, SetEvent, WaitForMultipleObjects},
    },
};
use windows_core::{w, Interface, HSTRING, PCWSTR, PWSTR};

type Win<T> = windows_core::Result<T>;

/// How long the recogniser may take once the person has let go.
const PATIENCE: Duration = Duration::from_secs(8);

/// Reads and frees a string that a COM call handed over.
unsafe fn take(text: PWSTR) -> String {
    let out = text.to_string().unwrap_or_default();
    CoTaskMemFree(Some(text.0 as _));
    out
}

/// "en-US" as the hexadecimal number the speech registry uses, "409".
pub fn number(language: &str) -> Option<u32> {
    // Windows answers 0x1000 for names it knows but has no number for; no recogniser can have that.
    match unsafe { LocaleNameToLCID(&HSTRING::from(language), 0) } {
        0 | 0x1000 => None,
        n => Some(n),
    }
}

/// Installed engines of one category that speak `language`, or all of them.
pub fn engines(category: PCWSTR, language: Option<u32>) -> Win<Vec<ISpObjectToken>> {
    unsafe {
        let list: ISpObjectTokenCategory = CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL)?;
        list.SetId(category, false)?;
        let wanted = language.map(|n| HSTRING::from(format!("Language={n:x}"))).unwrap_or_default();
        let found = list.EnumTokens(&wanted, None)?;
        let mut out = Vec::new();
        loop {
            let (mut token, mut got) = (None, 0);
            let _ = found.Next(1, &mut token, Some(&mut got));
            match token {
                Some(t) if got == 1 => out.push(t),
                _ => return Ok(out),
            }
        }
    }
}

/// What people call a language, such as "English (United States)".
pub fn called(code: &str) -> String {
    let mut name = [0u16; 128];
    let n = unsafe { GetLocaleInfoEx(&HSTRING::from(code), LOCALE_SENGLISHDISPLAYNAME, Some(&mut name)) };
    if n > 1 { String::from_utf16_lossy(&name[..n as usize - 1]) } else { code.into() }
}

/// Language names of the installed engines, for messages.
pub fn installed(category: PCWSTR) -> Vec<String> {
    let mut out: Vec<String> = engines(category, None)
        .unwrap_or_default()
        .iter()
        .filter_map(|t| unsafe {
            let numbers = take(t.OpenKey(w!("Attributes")).ok()?.GetStringValue(w!("Language")).ok()?);
            let n = u32::from_str_radix(numbers.split(';').next()?, 16).ok()?;
            let mut name = [0u16; 85];
            let len = LCIDToLocaleName(n, Some(&mut name), 0);
            (len > 1).then(|| String::from_utf16_lossy(&name[..len as usize - 1]))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The recogniser for a language, or a message that says how to get one.
pub fn find(language: &str) -> Result<ISpObjectToken, String> {
    let found = match number(language) {
        Some(n) => engines(SPCAT_RECOGNIZERS, Some(n)).unwrap_or_default().into_iter().next(),
        None => return Err(format!("\"{language}\" is not a language name Windows knows. Use one like en-US or de-DE.")),
    };
    found.ok_or_else(|| {
        let have = installed(SPCAT_RECOGNIZERS);
        let have = if have.is_empty() { "none".into() } else { have.join(", ") };
        format!(
            "Windows has no offline speech recogniser for {language} (installed: {have}). To add one, open Settings, \
             Time & language, Language & region, add the language or open its Language options, and install Speech recognition. \
             Windows offers it only for some languages."
        )
    })
}

/// What can be said just now. The names are already sayable.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Names {
    pub names: Vec<String>,
    pub apps: Vec<String>,
}

/// The latest names, with a signal so that names arriving while someone is talking still count.
pub struct Board {
    names: Mutex<(u64, Names)>,
    changed: HANDLE,
}
// A Windows event handle may be used from any thread.
unsafe impl Send for Board {}
unsafe impl Sync for Board {}

impl Board {
    pub fn new() -> Win<Self> {
        Ok(Self { names: Mutex::default(), changed: unsafe { CreateEventW(None, false, false, None)? } })
    }
    pub fn set(&self, names: Names) {
        let mut held = self.names.lock().unwrap();
        if held.1 != names {
            *held = (held.0 + 1, names);
            unsafe { drop(SetEvent(self.changed)) };
        }
    }
    pub fn latest(&self) -> Names {
        self.names.lock().unwrap().1.clone()
    }
    fn newer(&self, than: u64) -> Option<(u64, Names)> {
        let held = self.names.lock().unwrap();
        (held.0 != than).then(|| held.clone())
    }
}

impl Drop for Board {
    fn drop(&mut self) {
        unsafe { drop(CloseHandle(self.changed)) };
    }
}

const POINTING: &[&str] = &["click", "press", "select", "click the", "open the", "right click", "double click"];
const STARTING: &[&str] = &["open", "launch", "start", "switch to"];
/// "yes" and "no" are left out on purpose: a question is never answered by voice, because a recording could do that.
const FIXED: &[&str] = &[
    "scroll up", "scroll down", "page up", "page down", "again", "a little more", "next tab", "previous tab", "zoom in", "zoom out",
    "undo", "go back", "go forward", "press enter", "press tab", "press escape", "press control s", "press control a",
];
const WRITING: &[&str] = &["type", "write", "search for"];

/// sapi.h: SPRULETRANS_DICTATION, one word of free speech.
const ANY_WORD: SPSTATEHANDLE = SPSTATEHANDLE(-3isize as _);
/// sapi.h: SPFEI_FLAGCHECK, the two bits that every set of events must carry.
const EVENTS: u64 = 1 << 30 | 1 << 33 | 1 << SPEI_RECOGNITION.0 | 1 << SPEI_END_SR_STREAM.0;
const END: SPSTATEHANDLE = SPSTATEHANDLE(std::ptr::null_mut());

pub struct Ear {
    engine: ISpRecognizer,
    context: ISpRecoContext,
    commands: ISpRecoGrammar,
    /// Kept only so that it stays loaded.
    _free: ISpRecoGrammar,
    signal: HANDLE,
    english: bool,
    version: u64,
}

impl Ear {
    pub fn new(language: &str) -> Result<Self, String> {
        let token = find(language)?;
        Self::open(&token, language).map_err(|e| format!("Windows' speech recogniser could not start: {}", e.message()))
    }

    fn open(token: &ISpObjectToken, language: &str) -> Win<Self> {
        unsafe {
            let engine: ISpRecognizer = CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_ALL)?;
            engine.SetRecognizer(token)?;
            // Without this the engine would keep learning from what it hears and store that in the person's profile.
            engine.SetPropertyNum(w!("AdaptationOn"), 0)?;
            // A pause this long ends a phrase, in milliseconds.
            let _ = engine.SetPropertyNum(w!("ResponseSpeed"), 600);
            let _ = engine.SetPropertyNum(w!("ComplexResponseSpeed"), 600);
            let context = engine.CreateRecoContext()?;
            context.SetNotifyWin32Event()?;
            context.SetInterest(EVENTS, EVENTS)?;
            let signal = context.GetNotifyEventHandle();

            let commands = context.CreateGrammar(1)?;
            let free = context.CreateGrammar(2)?;
            free.LoadDictation(None, SPLO_STATIC)?;
            // Knowing what is on screen makes short commands far easier to hear than free speech, so free speech counts for less.
            free.cast::<ISpRecoGrammar2>()?.SetDictationWeight(0.3)?;
            free.SetDictationState(SPRS_ACTIVE)?;

            let ear = Self { engine, context, commands, _free: free, signal, english: language.to_lowercase().starts_with("en"), version: 0 };
            if ear.english {
                ear.rule(1, FIXED, None)?;
                ear.dictated(2)?;
                ear.commands.Commit(0)?;
                ear.on(1, true)?;
                ear.on(2, true)?;
            }
            Ok(ear)
        }
    }

    unsafe fn on(&self, rule: u32, on: bool) -> Win<()> {
        self.commands.SetRuleIdState(rule, if on { SPRS_ACTIVE } else { SPRS_INACTIVE })
    }

    unsafe fn start_of(&self, rule: u32) -> Win<SPSTATEHANDLE> {
        let mut start = SPSTATEHANDLE::default();
        let kind = (SPRAF_TopLevel.0 | SPRAF_Active.0 | SPRAF_Dynamic.0) as u32;
        self.commands.GetRule(&HSTRING::from(format!("r{rule}")), rule, kind, true, &mut start)?;
        self.commands.ClearRule(start)?;
        Ok(start)
    }

    unsafe fn state(&self, near: SPSTATEHANDLE) -> Win<SPSTATEHANDLE> {
        let mut new = SPSTATEHANDLE::default();
        self.commands.CreateNewState(near, &mut new)?;
        Ok(new)
    }

    unsafe fn words(&self, from: SPSTATEHANDLE, to: SPSTATEHANDLE, words: &str) -> Win<()> {
        self.commands.AddWordTransition(from, to, &HSTRING::from(words), w!(" "), SPWT_LEXICAL, 1.0, null())
    }

    /// One of `first`, followed by one of `then` if there is a second list.
    unsafe fn rule(&self, rule: u32, first: &[&str], then: Option<&[String]>) -> Win<()> {
        let start = self.start_of(rule)?;
        let middle = if then.is_some() { self.state(start)? } else { END };
        for verb in first {
            self.words(start, middle, verb)?;
        }
        for name in then.unwrap_or_default() {
            // A name the engine cannot pronounce is left out; the rest still work.
            let _ = self.words(middle, END, name);
        }
        Ok(())
    }

    /// "type ..." and the like, followed by one or more words of free speech.
    unsafe fn dictated(&self, rule: u32) -> Win<()> {
        let start = self.start_of(rule)?;
        let (before, after) = (self.state(start)?, self.state(start)?);
        for verb in WRITING {
            self.words(start, before, verb)?;
        }
        self.commands.AddRuleTransition(before, after, ANY_WORD, 1.0, null())?;
        self.commands.AddRuleTransition(after, after, ANY_WORD, 1.0, null())?;
        self.commands.AddWordTransition(after, END, None, None, SPWT_LEXICAL, 1.0, null())
    }

    unsafe fn load(&mut self, version: u64, n: &Names) -> Win<()> {
        self.on(3, false).ok();
        self.on(4, false).ok();
        // Other languages have other verbs, which DeepDive does not know yet: there the bare names and free speech are used.
        for (rule, verbs, names) in [(3, POINTING, &n.names), (4, STARTING, &n.apps)] {
            if self.english {
                self.rule(rule, verbs, Some(names))?;
            } else {
                let bare: Vec<&str> = names.iter().map(String::as_str).filter(|n| !["yes", "no"].contains(&n.to_lowercase().as_str())).collect();
                self.rule(rule, &bare, None)?;
            }
        }
        self.commands.Commit(0)?;
        self.on(3, !n.names.is_empty())?;
        self.on(4, !n.apps.is_empty())?;
        self.version = version;
        Ok(())
    }

    /// Waits until the person has let go, then gives the words and the least sure part's confidence.
    /// `Ok(None)` means nothing was understood.
    pub fn hear(&mut self, sound: &Arc<Sound>, board: &Board) -> Result<Option<(String, f32)>, String> {
        let mut result = self.listen(sound, board);
        sound.end();
        unsafe {
            let _ = self.engine.SetRecoState(SPRST_INACTIVE_WITH_PURGE);
            let _ = self.engine.SetInput(None, true);
            self.events(&mut Vec::new());
        }
        if let Ok(Some((text, _))) = &mut result {
            *text = tidy(text);
        }
        result
    }

    fn listen(&mut self, sound: &Arc<Sound>, board: &Board) -> Result<Option<(String, f32)>, String> {
        let bad = |e: windows_core::Error| format!("Windows' speech recogniser stopped: {}", e.message());
        loop {
            if let Some((version, names)) = board.newer(self.version) {
                unsafe { self.load(version, &names) }.map_err(bad)?;
            }
            let reading = Reading::new(sound);
            unsafe {
                self.engine.SetInput(&reading.stream, true).map_err(bad)?;
                self.engine.SetRecoState(SPRST_ACTIVE).map_err(bad)?;
            }
            let mut heard = Vec::new();
            let again = loop {
                let left = sound.released().map(|at| PATIENCE.saturating_sub(at.elapsed()));
                if left == Some(Duration::ZERO) {
                    reading.cut();
                    return Err("The speech recogniser took too long. Please try again.".into());
                }
                // Until release only the engine or new names can wake this; `Sound::release` ends the stream, which does too.
                let wait = left.unwrap_or(PATIENCE).as_millis() as u32;
                unsafe { WaitForMultipleObjects(&[self.signal, board.changed], false, wait) };
                if unsafe { self.events(&mut heard) } {
                    break false;
                }
                if board.newer(self.version).is_some() {
                    break true;
                }
            };
            if !again {
                let sure = heard.iter().map(|h: &(String, f32)| h.1).fold(1.0, f32::min);
                let text = heard.into_iter().map(|h| h.0).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ");
                return Ok((!text.is_empty()).then_some((text, sure)));
            }
            // The names on screen arrived after the talking began: hear the same sound again, this time knowing them.
            reading.cut();
            unsafe {
                let _ = self.engine.SetRecoState(SPRST_INACTIVE_WITH_PURGE);
                let until = Instant::now() + Duration::from_secs(1);
                while !self.events(&mut Vec::new()) && Instant::now() < until {
                    WaitForMultipleObjects(&[self.signal], false, 50);
                }
                self.engine.SetInput(None, true).map_err(bad)?;
            }
        }
    }

    /// Takes everything the engine has reported. True once the stream has ended.
    unsafe fn events(&self, heard: &mut Vec<(String, f32)>) -> bool {
        let mut ended = false;
        loop {
            let (mut e, mut got) = (SPEVENT::default(), 0);
            if self.context.GetEvents(1, &mut e, &mut got).is_err() || got == 0 {
                return ended;
            }
            match SPEVENTENUM(e._bitfield & 0xffff) {
                SPEI_END_SR_STREAM => ended = true,
                SPEI_RECOGNITION if e.lParam.0 != 0 => {
                    // The event owns the result, so taking it here also frees it.
                    let result = ISpRecoResult::from_raw(e.lParam.0 as _);
                    heard.extend(Self::read(&result));
                }
                _ => {}
            }
        }
    }

    unsafe fn read(result: &ISpRecoResult) -> Option<(String, f32)> {
        const WHOLE: u32 = u32::MAX;
        let mut text = PWSTR::null();
        result.GetText(WHOLE, WHOLE, true, &mut text, None).ok()?;
        if text.is_null() {
            return None;
        }
        let phrase = result.GetPhrase().ok()?;
        let sure = (*phrase).Base.Rule.SREngineConfidence.clamp(0.0, 1.0);
        CoTaskMemFree(Some(phrase as _));
        Some((take(text), sure))
    }
}
