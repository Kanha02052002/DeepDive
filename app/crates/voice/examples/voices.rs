//! Writes one WAV per voice and measures speed, memory and how lively each voice is: `voices <folder>`.
use deepdive_voice::kitten_says;
use std::time::Instant;
use windows::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};

fn memory() -> (usize, usize) {
    let mut m = PROCESS_MEMORY_COUNTERS::default();
    let _ = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, size_of_val(&m) as u32) };
    (m.WorkingSetSize >> 20, m.PeakWorkingSetSize >> 20)
}

/// Middle pitch in Hz and its spread in semitones, from the voiced parts.
fn pitch(s: &[f32]) -> (f32, f32) {
    let mut all: Vec<f32> = s.windows(1200).step_by(480).filter_map(|w| {
        let own: f32 = w[..800].iter().map(|v| v * v).sum();
        if own < 0.5 { return None; }
        let (lag, r) = (60..400).map(|l| {
            let (a, b) = (&w[..800], &w[l..l + 800]);
            let e: f32 = b.iter().map(|v| v * v).sum();
            (l, a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>() / (own * e).sqrt())
        }).max_by(|a, b| a.1.total_cmp(&b.1))?;
        (r > 0.8).then(|| 24000.0 / lag as f32)
    }).collect();
    all.sort_by(f32::total_cmp);
    if all.is_empty() { return (0.0, 0.0); }
    let at = |q: f32| all[(q * (all.len() - 1) as f32) as usize];
    (at(0.5), 12.0 * (at(0.85) / at(0.15)).log2())
}

fn main() {
    let to = std::path::PathBuf::from(std::env::args().nth(1).expect("a folder"));
    let t = Instant::now();
    kitten_says(&[]).unwrap();
    println!("start {} ms, memory {:?} MB", t.elapsed().as_millis(), memory());
    let text = "All done! I searched Google for the live status of train 12533, and the page is open now.";
    for who in ["grace", "serena", "iris", "martha", "eleanor", "edith"] {
        let t = Instant::now();
        let s = kitten_says(&[(who, text, 1.0)]).unwrap().remove(0);
        let took = t.elapsed().as_secs_f32();
        let long = s.len() as f32 / 48000.0;
        let f: Vec<f32> = s.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
        let loud = (f.iter().map(|v| v * v).sum::<f32>() / f.len() as f32).sqrt();
        let (hz, spread) = pitch(&f);
        println!("{who:8} {long:.1} s of speech, start and speech in {took:.2} s, pitch {hz:.0} Hz, spread {spread:.1}, loudness {loud:.3}, memory {:?}", memory());
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + s.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(24000u32.to_le_bytes());
        wav.extend(48000u32.to_le_bytes());
        wav.extend(b"\x02\0\x10\0data");
        wav.extend((s.len() as u32).to_le_bytes());
        wav.extend(s);
        std::fs::write(to.join(format!("{who}.wav")), wav).unwrap();
    }
}
