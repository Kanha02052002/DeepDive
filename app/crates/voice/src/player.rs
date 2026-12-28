//! Plays samples while holding very little sound ahead, so that stopping is quick even if the device is slow to obey.

use crate::{kitten, stream::format_at};
use std::{
    fs::File,
    io::Write,
    path::Path,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Media::Audio::*,
    System::Threading::{CreateEventW, WaitForSingleObject},
};
use windows_core::PSTR;

/// 20 ms, the most that is handed over at a time.
pub const fn piece(rate: u32) -> usize {
    rate as usize * 2 / 50
}
/// The same at the highest rate there is.
const PIECE: usize = piece(kitten::RATE);
/// Pieces the device holds: 80 ms.
const AHEAD: usize = 4;

pub trait Player {
    /// Takes one piece, waiting while the device is full.
    fn play(&mut self, piece: &[u8]) -> Result<(), String>;
    /// Waits until everything has been heard.
    fn finish(&mut self);
    /// Silence at once.
    fn stop(&mut self);
}

/// The default sound device, whichever it is when talking starts.
pub struct Speakers {
    device: HWAVEOUT,
    signal: HANDLE,
    /// Boxed, because the device keeps their addresses.
    parts: Vec<Box<Part>>,
    next: usize,
}

#[repr(C, align(16))]
struct Part {
    head: WAVEHDR,
    data: [u8; PIECE],
}

const HEADER: u32 = size_of::<WAVEHDR>() as u32;

fn check(code: u32) -> Result<(), String> {
    if code == 0 {
        return Ok(());
    }
    let mut text = [0u16; 256];
    unsafe { waveOutGetErrorTextW(code, &mut text) };
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    Err(String::from_utf16_lossy(&text[..end]))
}

impl Speakers {
    pub fn open(rate: u32) -> Result<Self, String> {
        unsafe {
            let signal = CreateEventW(None, false, false, None).map_err(|e| e.message())?;
            let mut device = HWAVEOUT::default();
            if let Err(why) = check(waveOutOpen(Some(&mut device), WAVE_MAPPER, &format_at(rate), signal.0 as usize, 0, CALLBACK_EVENT)) {
                let _ = CloseHandle(signal);
                return Err(why);
            }
            let mut new = Self { device, signal, parts: Vec::new(), next: 0 };
            for _ in 0..AHEAD {
                let mut part = Box::new(Part { head: WAVEHDR::default(), data: [0; PIECE] });
                part.head.lpData = PSTR(part.data.as_mut_ptr());
                part.head.dwBufferLength = PIECE as u32;
                check(waveOutPrepareHeader(device, &mut part.head, HEADER))?;
                new.parts.push(part);
            }
            Ok(new)
        }
    }
    fn wait_for(&self, part: usize) -> Result<(), String> {
        // The device changes the flags itself, and the bindings call the header unaligned.
        let flags = std::hint::black_box(&raw const self.parts[part].head.dwFlags);
        let busy = || unsafe { flags.read_unaligned() } & WHDR_INQUEUE != 0;
        let start = Instant::now();
        while busy() {
            if start.elapsed() > Duration::from_secs(2) {
                return Err("the sound device stopped responding".into());
            }
            unsafe { WaitForSingleObject(self.signal, 100) };
        }
        Ok(())
    }
}

impl Player for Speakers {
    fn play(&mut self, piece: &[u8]) -> Result<(), String> {
        self.wait_for(self.next)?;
        let part = &mut self.parts[self.next];
        part.data[..piece.len()].copy_from_slice(piece);
        part.head.dwBufferLength = piece.len() as u32;
        self.next = (self.next + 1) % AHEAD;
        check(unsafe { waveOutWrite(self.device, &mut part.head, HEADER) })
    }
    fn finish(&mut self) {
        for part in 0..AHEAD {
            let _ = self.wait_for(part);
        }
    }
    fn stop(&mut self) {
        unsafe { waveOutReset(self.device) };
    }
}

impl Drop for Speakers {
    fn drop(&mut self) {
        self.stop();
        unsafe {
            for part in &mut self.parts {
                waveOutUnprepareHeader(self.device, &mut part.head, HEADER);
            }
            waveOutClose(self.device);
            let _ = CloseHandle(self.signal);
        }
    }
}

/// Stands in for the speakers in tests, at their speed and with as much sound ahead. It writes down when each piece
/// would be heard, and gives no credit for `stop`: what it was handed counts as heard.
pub struct Pretend {
    times: File,
    samples: File,
    heard_until: Instant,
}

impl Pretend {
    /// `log` gets a "milliseconds-since-1970 bytes" line per piece and a "... stop" line per stop; the samples go next to it.
    pub fn open(log: &Path) -> std::io::Result<Self> {
        let append = |p: &Path| File::options().create(true).append(true).open(p);
        Ok(Self { times: append(log)?, samples: append(&log.with_extension("pcm"))?, heard_until: Instant::now() })
    }
}

impl Player for Pretend {
    fn play(&mut self, piece: &[u8]) -> Result<(), String> {
        let one = Duration::from_millis(20);
        let start = self.heard_until.max(Instant::now());
        thread::sleep((start + one).saturating_duration_since(Instant::now() + one * AHEAD as u32));
        let at = SystemTime::now() + start.saturating_duration_since(Instant::now());
        self.heard_until = start + one;
        let ms = at.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        writeln!(self.times, "{ms} {}", piece.len()).and_then(|_| self.samples.write_all(piece)).map_err(|e| e.to_string())
    }
    fn finish(&mut self) {
        thread::sleep(self.heard_until.saturating_duration_since(Instant::now()));
    }
    fn stop(&mut self) {
        let _ = writeln!(self.times, "{} stop", SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis());
    }
}
