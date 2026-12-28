//! Turns recorded speech into text with OpenAI's Whisper "tiny.en", on this computer. It writes what was said; names on
//! screen are only given to it as spelling hints, so nothing is bent towards a button that was not named.

use crate::{
    ear::Names,
    kitten,
    ort::{Model, Stop, Value},
    stream::RATE,
};
use std::{
    collections::HashMap,
    f32::consts::PI,
    ffi::{CStr, CString},
    path::PathBuf,
    sync::Arc,
};

const ENCODER: &str = "encoder_model_int8.onnx";
const DECODER: &str = "decoder_model_merged_int8.onnx";
const LAYERS: usize = 4;
const HEADS: i64 = 6;
const DEPTH: i64 = 64;
// Marks that are not words.
const END: usize = 50256;
const START: i64 = 50257;
const BEFORE: i64 = 50360;
const NOBODY: usize = 50361;
const NO_TIMES: i64 = 50362;
/// Speech scored below 0.07 for "nobody speaks" and every kind of silence and noise above 0.6.
const SILENT: f32 = 0.4;
/// The model hears 30 seconds at a time.
const SPAN: usize = 30 * RATE as usize;
const FRAMES: usize = 3000;
const STEP: usize = 160;
const WINDOW: usize = 400;
const BINS: usize = WINDOW / 2 + 1;
const MELS: usize = 80;
/// Hints cost time and, when there are too many, drown out the speech.
const HINTS: usize = 60;

pub fn folder() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().skip(1).map(|d| d.join("voices\\whisper-tiny")).find(|d| [ENCODER, DECODER, "vocab.json"].iter().all(|f| d.join(f).is_file()) && kitten::runtime(d).is_some())
}

/// It is here and knows this language.
pub fn knows(language: &str) -> bool {
    let l = language.to_lowercase();
    (l == "en" || l.starts_with("en-")) && folder().is_some()
}

pub struct Whisper {
    encoder: Model,
    decoder: Model,
    /// The letters of each token, and the way back.
    words: Vec<Vec<u8>>,
    ids: HashMap<Vec<u8>, i64>,
    /// Tokens that stand for sounds and drawings, such as "♪" and "[".
    never: Vec<usize>,
    outs: Vec<CString>,
    pasts: Vec<CString>,
    /// For each of the 80 bands its first bin and the weights from there.
    bands: Vec<(usize, Vec<f32>)>,
}

/// For looking at the same sound again and again while it grows.
pub struct Draft {
    pub stop: Arc<Stop>,
    /// What was written the last time. Most of it is still right, and checking it takes one step instead of one a word.
    words: Vec<usize>,
}

pub struct Said {
    pub text: String,
    pub sure: f32,
}

impl Whisper {
    pub fn open() -> Result<Self, String> {
        let dir = folder().ok_or("the files for understanding speech are not in DeepDive's folder")?;
        let dll = kitten::runtime(&dir).ok_or("onnxruntime.dll is missing")?;
        let vocab: HashMap<String, usize> =
            std::fs::read(dir.join("vocab.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or("vocab.json in voices\\whisper-tiny is damaged")?;
        let letters = letters();
        let mut words = vec![Vec::new(); END + 1];
        for (word, id) in &vocab {
            if *id < END {
                words[*id] = word.chars().filter_map(|c| letters.get(&c).copied()).collect();
            }
        }
        let ids = words.iter().enumerate().filter(|w| !w.1.is_empty()).map(|(i, w)| (w.clone(), i as i64)).collect();
        // Anything that no sentence people say to a computer contains. Brackets hold remarks such as [Music].
        let odd = |w: &Vec<u8>| w.iter().any(|b| b"[]{}()<>|~*_=^`\\".contains(b)) || String::from_utf8_lossy(w).contains(['♪', '♫', '「', '」', '♩', '♬']);
        let never = (0..END).filter(|&i| odd(&words[i])).chain(END + 1..NO_TIMES as usize + 1502).collect();
        let each = |f: &str| (0..LAYERS).flat_map(|l| ["decoder", "encoder"].into_iter().flat_map(move |s| ["key", "value"].map(move |x| (l, s, x)))).map(|(l, s, x)| CString::new(format!("{f}.{l}.{s}.{x}")).unwrap()).collect::<Vec<_>>();
        let mut outs = vec![CString::new("logits").unwrap()];
        outs.extend(each("present"));
        Ok(Self { encoder: Model::open(&dll, &dir.join(ENCODER), 4)?, decoder: Model::open(&dll, &dir.join(DECODER), 4)?, words, ids, never, outs, pasts: each("past_key_values"), bands: bands() })
    }

    pub fn draft(&self) -> Result<Draft, String> {
        Ok(Draft { stop: Arc::new(self.encoder.stop()?), words: Vec::new() })
    }

    /// 16-bit samples, 16000 a second. Nothing when nobody speaks. With a draft it fails once that is stopped.
    pub fn hear(&self, sound: &[u8], names: &Names, mut draft: Option<&mut Draft>) -> Result<Option<Said>, String> {
        let mut wave: Vec<f32> = sound.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
        if !level(&mut wave) {
            return Ok(None);
        }
        let hint = self.hint(names);
        let (mut text, mut sure) = (String::new(), 1f32);
        let mut rest = &wave[..];
        while !rest.is_empty() {
            let (now, later) = rest.split_at(cut(rest));
            rest = later;
            if let Some(s) = self.part(now, &hint, draft.as_deref_mut())? {
                if !text.is_empty() {
                    text.push(' ');
                }
                text += &s.text;
                sure = sure.min(s.sure);
            }
        }
        Ok((!text.is_empty()).then_some(Said { text, sure }))
    }

    fn part(&self, wave: &[f32], hint: &[i64], draft: Option<&mut Draft>) -> Result<Option<Said>, String> {
        let (stop, mut old) = draft.map_or((None, None), |d| (Some(&*d.stop), Some(&mut d.words)));
        let mut mel = self.mel(wave);
        let mel = self.encoder.floats(&mut mel, &[1, MELS as i64, FRAMES as i64])?;
        let heard = self.encoder.run(&[(c"input_features", &mel)], &[c"last_hidden_state"], stop)?.remove(0);

        let mut tokens = hint.to_vec();
        tokens.extend([START, NO_TIMES]);
        let first = tokens.len();
        // The end of it was made of a word cut in half.
        let mut known = old.as_ref().map_or(Vec::new(), |o| o[..o.len().saturating_sub(3)].to_vec());
        let mut checked = false;
        tokens.extend(known.iter().map(|&t| t as i64));
        let mut none = [0f32; 1];
        let mut past = Vec::new();
        for _ in &self.pasts {
            past.push(self.decoder.floats_of(&mut none, 0, &[1, HEADS, 0, DEPTH])?);
        }
        let outs: Vec<&CStr> = self.outs.iter().map(|o| o.as_c_str()).collect();
        let (mut out, mut total) = (Vec::new(), 0f32);
        // Nobody says more than this in the time.
        let most = wave.len() * 9 / RATE as usize + 12;
        loop {
            let again = !out.is_empty();
            let shape = [1, tokens.len() as i64];
            let ids = self.decoder.whole(&mut tokens, &shape)?;
            let mut flag = [again as u8];
            let flag = self.decoder.yes_or_no(&mut flag)?;
            let mut ins: Vec<(&CStr, &Value)> = vec![(c"input_ids", &ids), (c"encoder_hidden_states", &heard), (c"use_cache_branch", &flag)];
            ins.extend(self.pasts.iter().map(|p| p.as_c_str()).zip(&past));
            let mut new = self.decoder.run(&ins, &outs, stop)?.into_iter();
            let scores = new.next().ok_or("the speech model gave no answer")?;
            let scores = self.decoder.view(&scores)?;
            let size = scores.len() / shape[1] as usize;
            if !again {
                let row = &scores[(first - 2) * size..][..size];
                if share(row, NOBODY) > SILENT {
                    return Ok(None);
                }
            }
            // The likeliest next token after this row, and how likely it is.
            let next = |at: usize, start: bool| {
                let mut row = scores[at * size..][..size].to_vec();
                self.never.iter().filter(|&&n| n < size).for_each(|&n| row[n] = f32::NEG_INFINITY);
                if start {
                    (row[END], row[220]) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
                }
                let best = (0..size).max_by(|&a, &b| row[a].total_cmp(&row[b])).unwrap_or(END);
                (best, share(&row, best).max(1e-9).ln())
            };
            if !again && !known.is_empty() {
                let found: Vec<_> = (0..known.len()).map(|i| next(first - 1 + i, i == 0)).collect();
                if let Some(i) = found.iter().zip(&known).position(|(f, k)| f.0 != *k).filter(|_| !checked) {
                    // It has changed its mind from here on, so only what comes before is kept.
                    known.truncate(i);
                    checked = true;
                    tokens.truncate(first + i);
                    continue;
                }
                total = found.iter().map(|f| f.1).sum();
                out.append(&mut known);
            }
            let (best, likely) = next(shape[1] as usize - 1, out.is_empty());
            total += likely;
            for (i, v) in new.enumerate() {
                // What it made of the sound stays the same, and comes back empty from the second time on.
                if !again || i % 4 < 2 {
                    past[i] = v;
                }
            }
            if best == END {
                break;
            }
            out.push(best);
            if out.len() >= most || stuck(&out) {
                total = f32::NEG_INFINITY;
                break;
            }
            tokens = vec![best as i64];
        }
        if let Some(o) = &mut old {
            o.clone_from(&out);
        }
        let bytes: Vec<u8> = out.iter().flat_map(|&t| self.words.get(t).cloned().unwrap_or_default()).collect();
        let text = String::from_utf8_lossy(&bytes).trim().to_string();
        let sure = (total / (out.len() + 1) as f32).exp();
        Ok(text.chars().any(char::is_alphanumeric).then_some(Said { text, sure }))
    }

    /// Names as something that came before, which is how Whisper takes spellings. Written as a request in small letters,
    /// because it goes on in the same manner: of five ways to write this, it gave the most right requests and the fewest
    /// wrong ones that it was sure of.
    fn hint(&self, names: &Names) -> Vec<i64> {
        let mut out = vec![BEFORE];
        // What is on screen comes first; a computer has hundreds of apps, and they would leave no room.
        for (list, verb, most) in [(&names.names, "click", HINTS * 2 / 3), (&names.apps, "open", HINTS)] {
            for (i, name) in list.iter().enumerate() {
                let name = name.to_lowercase().replace('&', "and");
                let part = if i == 0 { format!(" {verb} {name}.") } else { format!(" {name},") };
                let mut left = part.as_bytes();
                let mut ids = Vec::new();
                while !left.is_empty() {
                    let Some(n) = (1..=left.len()).rev().find(|&n| self.ids.contains_key(&left[..n])) else { break };
                    ids.push(self.ids[&left[..n]]);
                    left = &left[n..];
                }
                if out.len() + ids.len() > most {
                    break;
                }
                out.extend(ids);
            }
        }
        if out.len() == 1 { Vec::new() } else { out }
    }

    /// Loudness in 80 bands, 100 times a second, on Whisper's scale.
    fn mel(&self, wave: &[f32]) -> Vec<f32> {
        let window: Vec<f32> = (0..WINDOW).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / WINDOW as f32).cos()).collect();
        let turn: Vec<(f32, f32)> = (0..WINDOW).map(|i| (2.0 * PI * i as f32 / WINDOW as f32).sin_cos()).map(|(s, c)| (c, -s)).collect();
        let mut out = vec![-10f32; MELS * FRAMES];
        let at = |i: isize| if i < 0 { wave.get(-i as usize) } else { wave.get(i as usize) }.copied().unwrap_or(0.0);
        for f in 0..FRAMES.min((wave.len() + WINDOW / 2).div_ceil(STEP)) {
            let from = (f * STEP) as isize - (WINDOW / 2) as isize;
            let part: Vec<(f32, f32)> = window.iter().enumerate().map(|(i, w)| (at(from + i as isize) * w, 0.0)).collect();
            let power: Vec<f32> = fourier(&part, 1, &turn)[..BINS].iter().map(|(a, b)| a * a + b * b).collect();
            for (m, (first, weights)) in self.bands.iter().enumerate() {
                let sum: f32 = weights.iter().zip(&power[*first..]).map(|(w, p)| w * p).sum();
                out[m * FRAMES + f] = sum.max(1e-10).log10();
            }
        }
        let top = out.iter().copied().fold(f32::MIN, f32::max);
        out.iter_mut().for_each(|v| *v = (v.max(top - 8.0) + 4.0) / 4.0);
        out
    }
}

/// Discrete Fourier transform by halving; `turn` holds the whole circle for the full length.
fn fourier(x: &[(f32, f32)], step: usize, turn: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let n = x.len();
    let times = |a: (f32, f32), b: (f32, f32)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
    if n % 2 == 1 {
        return (0..n)
            .map(|k| x.iter().enumerate().fold((0.0, 0.0), |s, (i, v)| {
                let t = times(*v, turn[i * k % n * step]);
                (s.0 + t.0, s.1 + t.1)
            }))
            .collect();
    }
    let half = |odd: usize| fourier(&x.iter().skip(odd).step_by(2).copied().collect::<Vec<_>>(), step * 2, turn);
    let (even, odd) = (half(0), half(1));
    let mut out = vec![(0.0, 0.0); n];
    for k in 0..n / 2 {
        let t = times(odd[k], turn[k * step]);
        out[k] = (even[k].0 + t.0, even[k].1 + t.1);
        out[k + n / 2] = (even[k].0 - t.0, even[k].1 - t.1);
    }
    out
}

/// Triangles on the mel scale that Whisper was taught with (Slaney's).
fn bands() -> Vec<(usize, Vec<f32>)> {
    let k = 6.4f32.ln() / 27.0;
    let hertz = |m: f32| if m < 15.0 { m * 200.0 / 3.0 } else { 1000.0 * ((m - 15.0) * k).exp() };
    let top = 15.0 + 8f32.ln() / k;
    let edge: Vec<f32> = (0..MELS + 2).map(|i| hertz(top * i as f32 / (MELS + 1) as f32)).collect();
    edge.windows(3)
        .map(|e| {
            let all: Vec<f32> = (0..BINS)
                .map(|b| {
                    let f = b as f32 * RATE as f32 / WINDOW as f32;
                    ((f - e[0]) / (e[1] - e[0])).min((e[2] - f) / (e[2] - e[1])).max(0.0) * 2.0 / (e[2] - e[0])
                })
                .collect();
            let first = all.iter().position(|w| *w > 0.0).unwrap_or(0);
            let last = all.iter().rposition(|w| *w > 0.0).unwrap_or(0);
            (first, all[first..=last].to_vec())
        })
        .collect()
}

/// Brings a quiet microphone up to a normal level. False when there is nothing but silence.
fn level(wave: &mut [f32]) -> bool {
    let mut sizes: Vec<f32> = wave.iter().map(|v| v.abs()).collect();
    if sizes.len() < RATE as usize / 5 {
        return false;
    }
    // Not the very loudest, which may be a click of the key.
    let at = sizes.len() - 1 - sizes.len() / 1000;
    let peak = *sizes.select_nth_unstable_by(at, f32::total_cmp).1;
    if peak < 0.0005 {
        return false;
    }
    let gain = (0.7 / peak).min(20.0);
    wave.iter_mut().for_each(|v| *v = (*v * gain).clamp(-1.0, 1.0));
    true
}

/// Where to end this part: everything if it fits, otherwise the quietest moment near the end, so that no word is cut.
fn cut(wave: &[f32]) -> usize {
    if wave.len() <= SPAN {
        return wave.len();
    }
    quietest(wave, SPAN * 2 / 3, SPAN)
}

/// The same for 16-bit samples as they are recorded, between two places in them.
pub fn pause(sound: &[u8], from: usize, to: usize) -> usize {
    let wave: Vec<f32> = sound.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32).collect();
    quietest(&wave, from / 2, to / 2) * 2
}

/// The middle of the quietest tenth of a second between two places.
fn quietest(wave: &[f32], from: usize, to: usize) -> usize {
    let slice = RATE as usize / 10;
    (from..to - slice).step_by(slice / 2).min_by(|&a, &b| {
        let loud = |i: usize| wave[i..i + slice].iter().map(|v| v * v).sum::<f32>();
        loud(a).total_cmp(&loud(b))
    }).unwrap_or(from) + slice / 2
}

/// The same words over and over, which such models fall into when they understand nothing.
fn stuck(out: &[usize]) -> bool {
    (1..=6).any(|n| out.len() >= n * 4 && (1..4).all(|k| out[out.len() - n..] == out[out.len() - n * (k + 1)..out.len() - n * k]))
}

fn share(row: &[f32], of: usize) -> f32 {
    let top = row.iter().copied().fold(f32::MIN, f32::max);
    let sum: f32 = row.iter().map(|v| (v - top).exp()).sum();
    row.get(of).map_or(0.0, |v| (v - top).exp() / sum)
}

/// The vocabulary writes every byte as a visible letter; this is the way back.
fn letters() -> HashMap<char, u8> {
    let seen = |b: u32| (33..127).contains(&b) || (161..173).contains(&b) || (174..256).contains(&b);
    let mut next = 256;
    (0..256u32)
        .map(|b| {
            let c = if seen(b) { b } else { next += 1; next - 1 };
            (char::from_u32(c).unwrap(), b as u8)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fast_transform_is_right() {
        let turn: Vec<(f32, f32)> = (0..WINDOW).map(|i| (2.0 * PI * i as f32 / WINDOW as f32).sin_cos()).map(|(s, c)| (c, -s)).collect();
        // A tone that fits exactly into bin 25 leaves nothing anywhere else.
        let x: Vec<(f32, f32)> = (0..WINDOW).map(|i| ((2.0 * PI * 25.0 * i as f32 / WINDOW as f32).cos(), 0.0)).collect();
        for (k, (a, b)) in fourier(&x, 1, &turn)[..BINS].iter().enumerate() {
            let size = (a * a + b * b).sqrt();
            assert!((size - if k == 25 { 200.0 } else { 0.0 }).abs() < 0.02, "{k}: {size}");
        }
    }

    #[test]
    fn long_talk_is_cut_in_a_pause() {
        let r = RATE as usize;
        let mut wave = vec![0.5f32; 50 * r];
        wave[24 * r..24 * r + r / 2].fill(0.0);
        let at = cut(&wave);
        assert!((24 * r..24 * r + r / 2).contains(&at), "{at}");
        assert_eq!(cut(&wave[..SPAN]), SPAN);
        let sound: Vec<u8> = wave.iter().flat_map(|v| ((v * 9000.0) as i16).to_le_bytes()).collect();
        let at = pause(&sound, 40 * r, 60 * r);
        assert!(at % 2 == 0 && (48 * r..49 * r).contains(&at), "{at}");
    }

    #[test]
    fn a_draft_saves_time_and_changes_no_word() {
        if folder().is_none() {
            return;
        }
        let file = std::env::temp_dir().join(format!("deepdive-draft-{}.wav", std::process::id()));
        crate::mouth::to_file("Write a short message to my brother, tell him that the train arrives at nine, and ask him to bring the blue umbrella.", &file).unwrap();
        let all = std::fs::read(&file).unwrap();
        let _ = std::fs::remove_file(&file);
        let (whisper, names) = (Whisper::open().unwrap(), Names::default());
        let mut draft = whisper.draft().unwrap();
        let mut times = [0; 2];
        for end in (44 + 24_000..all.len()).step_by(24_000) {
            let mut hear = |i: usize, draft: Option<&mut Draft>| {
                let began = std::time::Instant::now();
                let said = whisper.hear(&all[44..end], &names, draft).unwrap().map(|s| s.text);
                times[i] += began.elapsed().as_millis();
                said
            };
            // Checked together the numbers come out a little different, enough to turn a comma into a full stop. That is why
            // the final text is always made without a draft.
            let (plain, drafted) = (hear(0, None), hear(1, Some(&mut draft)));
            if plain != drafted {
                println!("{plain:?}\n  with a draft {drafted:?}");
            }
            let words = |t: Option<String>| t.unwrap_or_default().to_lowercase().replace(|c: char| !c.is_alphanumeric() && c != ' ', "");
            assert_eq!(words(plain), words(drafted));
        }
        println!("without a draft {} ms, with one {} ms", times[0], times[1]);
        draft.stop.now();
        assert!(whisper.hear(&all[44..], &names, Some(&mut draft)).is_err());
    }

    #[test]
    fn repeating_itself_is_noticed() {
        assert!(stuck(&[1, 2, 3, 3, 3, 3]) && stuck(&[9, 1, 2, 1, 2, 1, 2, 1, 2]));
        assert!(!stuck(&[1, 2, 1, 2, 1, 2]) && !stuck(&[]));
    }

    #[test]
    fn quiet_is_raised_and_silence_is_silence() {
        let mut quiet: Vec<f32> = (0..16000).map(|i| (i as f32 * 0.1).sin() * 0.05).collect();
        assert!(level(&mut quiet) && quiet.iter().copied().fold(0.0, f32::max) > 0.6);
        assert!(!level(&mut vec![0.0; 16000]) && !level(&mut vec![0.5; 100]));
    }

    /// Measures the whole way from sound to request on a folder of recordings named `NN-voice.wav`, with the sentences in
    /// `lines.txt` beside it. Left out of an ordinary run, because the recordings are not
    /// in the repository:
    ///
    ///     DEEPDIVE_CLIPS=<folder> cargo test --release -p deepdive-voice --lib -- --ignored --nocapture measures
    #[test]
    #[ignore]
    fn measures() {
        let Ok(dir) = std::env::var("DEEPDIVE_CLIPS").map(PathBuf::from) else { return };
        let lines: Vec<String> = std::fs::read_to_string(dir.join("lines.txt")).unwrap().lines().map(str::to_string).collect();
        let list = |s: &str| s.split(", ").map(str::to_string).collect::<Vec<_>>();
        let names = Names { names: list("File, Edit, View, Bold, Italic, Save draft, Dark theme, Network & internet, Minimise, Maximise, Close, Home, Insert, Page layout, References, Mailings, Review, Font size, Paragraph, Styles, Find, Replace, Select, Dictate, Editor, Zoom in, Zoom out"), apps: list("Access, Adobe Acrobat, Audacity, Blender, Bluetooth, Calculator, Calendar, Camera, Clock, Discord, Docker Desktop, Excel, File Explorer, Firefox, Git Bash, Google Chrome, Media Player, Microsoft Edge, Notepad, Obsidian, OneNote, Outlook, Paint, Photos, PowerPoint, Settings, Spotify, Steam, Task Manager, Teams, Terminal, Visual Studio Code, VLC, WhatsApp, Word, Zoom") };
        let plain = |s: &str| s.to_lowercase().replace('+', " ").replace("30%", "thirty percent").replace("25", "twenty five").replace("10:00", "ten").replace("10", "ten").replace("control", "ctrl").replace("mise ", "mize ").replace("rise ", "rize ").chars().filter(|c| c.is_alphanumeric() || *c == ' ').collect::<String>().split_whitespace().map(str::to_string).collect::<Vec<_>>();
        let whisper = Whisper::open().unwrap();
        let mut files: Vec<_> = std::fs::read_dir(dir.join("wav")).unwrap().map(|f| f.unwrap().path()).collect();
        files.sort();
        let (mut all, mut wrong, mut exact, mut clips, mut sure) = (0, 0, 0, 0, [[0; 2]; 2]);
        for f in files {
            let name = f.file_name().unwrap().to_string_lossy().to_string();
            let Some(i) = name.get(..2).and_then(|n| n.parse::<usize>().ok()).filter(|&i| i < lines.len()) else { continue };
            let bytes = std::fs::read(&f).unwrap();
            let start = bytes.windows(4).position(|w| w == b"data").unwrap() + 8;
            let said = whisper.hear(&bytes[start..], &names, None).unwrap().unwrap_or(Said { text: String::new(), sure: 0.0 });
            let text = crate::words::written(&said.text, &names);
            let (want, got) = (plain(&lines[i]), plain(&text));
            let mut row: Vec<usize> = (0..=got.len()).collect();
            for (a, w) in want.iter().enumerate() {
                let mut last = std::mem::replace(&mut row[0], a + 1);
                for (b, g) in got.iter().enumerate() {
                    let here = (last + (w != g) as usize).min(row[b] + 1).min(row[b + 1] + 1);
                    last = std::mem::replace(&mut row[b + 1], here);
                }
            }
            (all, wrong, clips) = (all + want.len(), wrong + row[got.len()], clips + 1);
            let right = want.concat() == got.concat();
            exact += right as usize;
            sure[right as usize][(said.sure >= 0.7) as usize] += 1;
            if !right {
                println!("  {name}: {text} ({:.2}), not {}", said.sure, lines[i]);
            }
        }
        println!("{clips} clips, {:.1}% of words wrong, {exact} exactly right; trusted: {} of {exact} right ones, {} of {} wrong ones", wrong as f32 / all as f32 * 100.0, sure[1][1], sure[0][1], clips - exact);
        assert!(clips > 0 && exact * 10 >= clips * 8);
    }
}
