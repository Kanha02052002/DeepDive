//! Waits for its name. Only loudness is looked at until somebody begins to speak; then the first moment of that is turned
//! into text here, compared with the name and forgotten. The microphone is shut while DeepDive listens or talks.

use crate::{
    ear::Names,
    helper::{log, loudness, problem, source, Room, Shared},
    stream::{BYTES_PER_SECOND, SLICE},
    whisper::knows,
    words::{after_any, written},
};
use deepdive_types::trace;
use std::{
    collections::VecDeque,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

/// How much sound from before somebody spoke up is kept, or the first letter would be missing: 300 ms.
const BEFORE: usize = 6;
/// A pause of 300 ms ends what may have been the name.
const PAUSE: usize = 6;
/// The name comes first, so 1.6 seconds are enough.
const MOST: usize = 32;
/// Trying out the name ends by itself after this long.
const TRY: Duration = Duration::from_secs(20);

/// Cuts out the first moment of everything that is said.
#[derive(Default)]
pub struct Gate {
    room: Room,
    /// Slices of sound: a little of the past, or everything since somebody spoke up.
    held: VecDeque<[u8; SLICE]>,
    speaking: bool,
    loud: usize,
    quiet: usize,
    /// This talk has been looked at already.
    done: bool,
}

impl Gate {
    pub fn add(&mut self, slice: &[u8; SLICE]) -> Option<Vec<u8>> {
        // Microphones that take out noise give perfect silence between words, so that counts as a room too.
        let loud = self.room.loud(loudness(slice));
        self.quiet = if loud { 0 } else { self.quiet + 1 };
        self.loud = if loud { self.loud + 1 } else if self.speaking { self.loud } else { 0 };
        self.held.push_back(*slice);
        if self.quiet >= PAUSE && (self.done || self.speaking) {
            let part = (!self.done && self.loud >= 4).then(|| self.take());
            (self.speaking, self.done, self.loud) = (false, false, 0);
            return part;
        }
        if self.done || !self.speaking {
            self.speaking |= !self.done && self.loud >= 2;
            while self.held.len() > BEFORE + 2 {
                self.held.pop_front();
            }
            return None;
        }
        if self.held.len() >= MOST {
            self.done = true;
            return Some(self.take());
        }
        None
    }
    fn take(&mut self) -> Vec<u8> {
        self.held.drain(..).flatten().collect()
    }
}

/// Runs for as long as the helper does.
pub fn watch(shared: Arc<Shared>, name: String) {
    let mut told = false;
    loop {
        shared.wait_idle();
        if let Err(why) = once(&shared, &name, &mut told) {
            if !std::mem::replace(&mut told, true) {
                problem(format!("DeepDive cannot listen for its name just now. {why}"));
            }
            thread::sleep(Duration::from_secs(10));
        }
    }
}

/// Listens until something else needs the microphone or the name was said.
fn once(shared: &Shared, name: &str, told: &mut bool) -> Result<(), String> {
    let mut source = source(shared.setup.wake_wav.as_deref(), shared.setup.devices)?;
    log("wake", "waiting for the name");
    let (mut gate, mut slice) = (Gate::default(), [0u8; SLICE]);
    loop {
        source(&mut slice)?;
        *told = false;
        if !shared.idle() {
            return Ok(());
        }
        let Some(part) = gate.add(&slice) else { continue };
        if !look(shared, &part, name)?.1 {
            continue;
        }
        // What follows in the same breath belongs to the request, so it is kept until the real listening has begun.
        // Talk that is still going on is a request that has begun; after a pause it was the name alone.
        let name = if part.len() < MOST * SLICE { part.len() } else { 0 };
        if !shared.wake(part, name) {
            return Ok(());
        }
        for _ in 0..60 {
            source(&mut slice)?;
            if !shared.keep_more(&slice) {
                return Ok(());
            }
        }
        shared.forget();
        return Ok(());
    }
}

/// What was said, and whether that is the name. The log gets the words only while the person tries the name: at other times
/// they are other people's talk.
fn look(shared: &Shared, part: &[u8], name: &str) -> Result<(String, bool), String> {
    let whisper = shared.whisper()?;
    let began = Instant::now();
    let hint = Names { names: Vec::new(), apps: vec![name.into()] };
    let text = whisper.hear(part, &hint, None)?.map_or(String::new(), |h| h.text);
    let ok = after_any(&text, name, &shared.setup.sounds).is_some();
    log("wake", format_args!("looked at {:.1} s in {} ms: {}", part.len() as f32 / BYTES_PER_SECOND as f32, began.elapsed().as_millis(), if ok { "the name" } else { "not the name" }));
    Ok((text, ok))
}

/// Lets the person try the name: it is heard exactly as `watch` hears it, but nothing is woken.
pub fn try_name(shared: &Shared, name: &str, number: u32) {
    log("wake", "the name is being tried");
    if let Err(why) = tries(shared, name, number) {
        if shared.trying(number) {
            problem(format!("DeepDive cannot listen for its name just now. {why}"));
        }
    }
    shared.end_try(Some(number));
    log("wake", "the try is over");
}

fn tries(shared: &Shared, name: &str, number: u32) -> Result<(), String> {
    if !knows(&shared.setup.language) {
        return Err("That works in English only for now, and needs the files in voices\\whisper-tiny.".into());
    }
    let mut source = source(shared.setup.wake_wav.as_deref(), shared.setup.devices)?;
    let (mut gate, mut slice, end) = (Gate::default(), [0u8; SLICE], Instant::now() + TRY);
    while shared.trying(number) && Instant::now() < end {
        source(&mut slice)?;
        if shared.talking() {
            gate = Gate::default(); // it must not hear itself
            continue;
        }
        let Some(part) = gate.add(&slice) else { continue };
        let (text, ok) = look(shared, &part, name)?;
        let text: String = written(&text, &Names::default()).chars().take(60).collect();
        // An empty text would mean that the try is over.
        if !text.trim().is_empty() {
            log("wake", format_args!("tried: {}", trace::request(&text)));
            shared.tried(number, text, ok);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(parts: &[(i16, usize)]) -> Vec<usize> {
        let mut gate = Gate::default();
        let mut out = Vec::new();
        for &(size, slices) in parts {
            for _ in 0..slices {
                let mut s = [0u8; SLICE];
                s.chunks_exact_mut(2).enumerate().for_each(|(i, b)| b.copy_from_slice(&(if i % 2 == 0 { size } else { -size }).to_le_bytes()));
                out.extend(gate.add(&s).map(|p| p.len() / SLICE));
            }
        }
        out
    }

    #[test]
    fn only_the_beginning_of_talk_is_looked_at() {
        assert!(run(&[(30, 2000)]).is_empty(), "a quiet room costs nothing");
        let short = run(&[(30, 60), (3000, 14), (30, 20)]);
        assert!(short.len() == 1 && (18..=28).contains(&short[0]), "{short:?}");
        assert_eq!(run(&[(30, 60), (3000, 34), (30, 20)]), [MOST], "one look at a longer sentence");
        assert_eq!(run(&[(30, 60), (3000, 12), (30, 20), (3000, 12), (30, 20)]).len(), 2);
        assert!(run(&[(30, 60), (9000, 1), (30, 40)]).is_empty(), "a click is not a word");
        assert!(run(&[(0, 100)]).is_empty());
    }
}
