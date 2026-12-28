//! The KittenTTS voices (KittenML/kitten-tts-2-nano, Apache-2.0): women of different characters, on this computer.
//!
//! This small model has no switch for moods. A mood here is the woman whose character suits it, and her pace.

use crate::{ort::Model, say::Sayer};
use deepdive_types::Tone;
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

/// Samples in a second.
pub const RATE: u32 = 24000;
/// They are recorded far louder than Windows' voice; this brings them to its level.
const LOUD: f32 = 0.45 * 32767.0;
/// One row of 256 numbers for each length of text.
const ROWS: usize = 510;
const ROW: usize = 256;

/// The folder with everything the voices need: next to the program or above it, as for the models.
pub fn folder() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().skip(1).map(|d| d.join("voices\\kitten-nano")).find(|d| ["words.txt", "voices_en.npz", "vocab.json", "onnxruntime.dll", MODEL].iter().all(|f| d.join(f).is_file()))
}
const MODEL: &str = "kitten_tts_2_nano_en.onnx";

/// Microsoft's ONNX Runtime, which the models in the folders beside each other share.
pub fn runtime(near: &Path) -> Option<PathBuf> {
    [near.to_path_buf(), near.parent()?.join("kitten-nano")].into_iter().map(|d| d.join("onnxruntime.dll")).find(|f| f.is_file())
}

/// Who speaks, and how fast, when `who` was chosen in the settings.
pub fn cast(who: &str, tone: Tone) -> (&'static str, f32) {
    let fixed = [("grace", 1.0), ("serena", 1.0), ("iris", 1.0), ("eleanor", 1.0), ("martha", 1.05), ("edith", 1.0)];
    if let Some(&(name, pace)) = fixed.iter().find(|f| f.0 == who) {
        let more = match tone {
            Tone::Glad => 1.06,
            Tone::Sorry => 0.94,
            Tone::Asking | Tone::Plain => 1.0,
        };
        return (name, pace * more);
    }
    match tone {
        Tone::Plain => ("grace", 1.0),
        // Measured: Martha's voice moves a lot and is clear, Eleanor's moves the least. Serena's moves most, but Windows'
        // recogniser understood her least, so she speaks only when chosen.
        Tone::Glad => ("martha", 1.06),
        Tone::Asking => ("iris", 1.0),
        Tone::Sorry => ("eleanor", 0.95),
    }
}

pub struct Kitten {
    model: Model,
    sayer: Sayer,
    vocab: HashMap<char, i64>,
    voices: PathBuf,
    /// Where each voice's numbers start in that file.
    starts: HashMap<String, u64>,
}

impl Kitten {
    pub fn open(folder: &Path) -> Result<Self, String> {
        let bad = |what: &str| format!("a file of the KittenTTS voices is damaged: {what}");
        let sayer = Sayer::open(folder).ok_or_else(|| bad("words.txt"))?;
        let vocab = std::fs::read(folder.join("vocab.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(|| bad("vocab.json"))?;
        let voices = folder.join("voices_en.npz");
        let starts = index(&voices).filter(|s| !s.is_empty()).ok_or_else(|| bad("voices_en.npz"))?;
        let model = Model::open(&folder.join("onnxruntime.dll"), &folder.join(MODEL), 2)?;
        Ok(Self { model, sayer, vocab, voices, starts })
    }

    /// One sentence as 16-bit samples, or nothing if it is not in Latin letters.
    pub fn sound(&self, text: &str, voice: &str, pace: f32) -> Result<Option<Vec<u8>>, String> {
        let mut out = Vec::new();
        for sounds in self.sayer.sounds(text) {
            let mut tokens = vec![0i64];
            tokens.extend(sounds.chars().filter_map(|c| self.vocab.get(&c)));
            tokens.extend([10, 0]);
            let mut style = self.row(voice, tokens.len() - 1).ok_or("a KittenTTS voice could not be read")?;
            let (wave, frames) = self.model.speak(&mut tokens, &mut style, pace)?;
            // The model ends with a mark of its own that is not speech. It counts silence at the start too, but the first
            // consonant begins inside it, so there only what is really quiet is cut.
            let total: i64 = frames.iter().sum();
            let one = (wave.len() / total.max(1) as usize).max(1);
            let end = wave.len().saturating_sub((frames.last().copied().unwrap_or(0) - 1).max(0) as usize * one);
            let wave = &wave[..end];
            let first = wave.iter().position(|s| s.abs() > 0.002).unwrap_or(0).saturating_sub(RATE as usize / 40);
            let wave = &wave[first..];
            if wave.is_empty() {
                continue;
            }
            let level = LOUD * match voice {
                "iris" => 2.0,
                "edith" => 1.35,
                "martha" => 1.25,
                "serena" => 0.8,
                _ => 1.1,
            };
            let fade = 120.min(wave.len() / 8).max(1);
            for (i, s) in wave.iter().enumerate() {
                let edge = (i.min(wave.len() - 1 - i) as f32 / fade as f32).min(1.0);
                out.extend(((s.clamp(-1.0, 1.0) * edge * level) as i16).to_le_bytes());
            }
            out.resize(out.len() + RATE as usize / 6 * 2, 0);
        }
        Ok((!out.is_empty()).then_some(out))
    }

    fn row(&self, voice: &str, tokens: usize) -> Option<Vec<f32>> {
        let mut file = File::open(&self.voices).ok()?;
        file.seek(SeekFrom::Start(self.starts.get(voice)? + (tokens.min(ROWS - 1) * ROW * 4) as u64)).ok()?;
        let mut bytes = [0; ROW * 4];
        file.read_exact(&mut bytes).ok()?;
        Some(bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect())
    }
}

/// Reads the contents list at the end of a zip file whose parts are not compressed.
fn index(zip: &Path) -> Option<HashMap<String, u64>> {
    let mut file = File::open(zip).ok()?;
    let size = file.metadata().ok()?.len();
    let mut read = |at: u64, n: usize| {
        let mut b = vec![0; n];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut b).ok().map(|_| b)
    };
    let tail = read(size.checked_sub(4096.min(size))?, 4096.min(size) as usize)?;
    let end = tail.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let long = |b: &[u8], at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize);
    let short = |b: &[u8], at: usize| Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize);
    let (length, start) = (long(&tail, end + 12)?, long(&tail, end + 16)?);
    let list = read(start as u64, length.min(1 << 20))?;
    let (mut out, mut at) = (HashMap::new(), 0);
    while list.get(at..at + 4) == Some(b"PK\x01\x02") {
        let (name, extra, note) = (short(&list, at + 28)?, short(&list, at + 30)?, short(&list, at + 32)?);
        let here = long(&list, at + 42)? as u64;
        let head = read(here, 30)?;
        let data = here + 30 + (short(&head, 26)? + short(&head, 28)?) as u64;
        // Then the header of the numbers themselves.
        let numbers = read(data, 128)?;
        if short(&list, at + 10)? == 0 && numbers.starts_with(b"\x93NUMPY\x01") && numbers.windows(10).any(|w| w == b"(510, 256)") {
            let key = String::from_utf8_lossy(&list[at + 46..at + 46 + name]).trim_end_matches(".npy").to_string();
            out.insert(key, data + 10 + short(&numbers, 8)? as u64);
        }
        at += 46 + name + extra + note;
    }
    Some(out)
}
