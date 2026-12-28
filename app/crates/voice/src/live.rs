//! Words while the person is still talking: what was said so far is turned into text again and again, until they let go.
//! It is only for them to see. What counts is made afterwards from the whole recording, as if this had never been.

use crate::{
    ear::Board,
    helper::{emit, log, Shared},
    stream::{Sound, BYTES_PER_SECOND},
    whisper::{pause, Whisper},
    words::written,
};
use deepdive_types::{trace, Event};
use std::time::{Duration, Instant};

/// Loud slices of 50 ms before the first words, and before each later look.
const FIRST: usize = 8;
const MORE: usize = 2;
/// Fast computers need not look more often than this.
const EVERY: Duration = Duration::from_millis(700);
/// The more there is, the longer each look takes. So once this much waits, all but its end is written down for good.
const LONG: usize = 12 * BYTES_PER_SECOND as usize;
/// Less sure than this is mostly made up.
const LEAST: f32 = 0.3;

pub fn words(shared: &Shared, board: &Board, sound: &Sound, whisper: &Whisper) {
    let Ok(mut draft) = whisper.draft() else { return };
    sound.stop_at_release(draft.stop.clone());
    let (mut settled, mut from, mut shown) = (String::new(), 0, String::new());
    let (mut need, mut next) = (FIRST, Instant::now());
    while let Some((part, spoken)) = sound.more_speech(from, need, next) {
        let (began, names) = (Instant::now(), board.latest());
        let mut sure = 1f32;
        let mut hear = |part: &[u8]| {
            let said = whisper.hear(part, &names, Some(&mut draft))?.filter(|s| s.sure >= LEAST);
            sure = said.as_ref().map_or(sure, |s| sure.min(s.sure));
            Ok::<_, String>(said.map_or(String::new(), |s| s.text))
        };
        let mut look = || {
            let mut rest = &part[..];
            if part.len() > LONG {
                let at = pause(&part, LONG / 2, part.len() - BYTES_PER_SECOND as usize);
                settled = format!("{settled} {}", hear(&part[..at])?);
                from += at;
                rest = &part[at..];
            }
            Ok::<_, String>(format!("{settled} {}", hear(rest)?))
        };
        // It fails when the person lets go in the middle of it. Any other trouble comes up again with the whole recording.
        let Ok(all) = look() else { return };
        let all = all.trim();
        let text = written(if sound.named() { shared.setup.after_name(all) } else { all }, &names);
        let took = began.elapsed();
        if text.chars().any(char::is_alphanumeric) && text != shown {
            sound.while_held(|| emit(Event::Hearing { text: text.clone() }));
            log("voice", format_args!("so far, {:.1} s of sound in {} ms, {:.0}% sure: {}", part.len() as f32 / BYTES_PER_SECOND as f32, took.as_millis(), sure * 100.0, trace::request(&text)));
            shown = text;
        }
        // At least as much rest as work, so that a slow computer keeps up with everything else.
        (need, next) = (spoken + MORE, (began + EVERY).max(Instant::now() + took));
    }
}
