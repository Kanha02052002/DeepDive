//! Sound as Windows' speech engines want it: COM streams of 16 kHz, 16-bit, one-channel samples.

use crate::ort::Stop;
use std::{
    ffi::c_void,
    sync::{Arc, Condvar, Mutex},
    time::Instant,
};
use windows::Win32::{
    Foundation::{E_NOTIMPL, E_OUTOFMEMORY, S_OK},
    Media::{Audio::WAVEFORMATEX, Speech::*},
    System::Com::*,
};
use windows_core::{implement, GUID, HRESULT};

pub const RATE: u32 = 16_000;
pub const BYTES_PER_SECOND: u32 = RATE * 2;
/// 50 ms: one loudness reading, so 20 a second.
pub const SLICE: usize = BYTES_PER_SECOND as usize / 20;
/// SPDFID_WaveFormatEx from sapi.h, which the bindings leave out.
pub const WAVE: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);

pub fn format() -> WAVEFORMATEX {
    format_at(RATE)
}

pub fn format_at(rate: u32) -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: 1,
        nChannels: 1,
        nSamplesPerSec: rate,
        nAvgBytesPerSec: rate * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}

/// One press of the talk key. It lives only in memory and is dropped as soon as it has been understood.
#[derive(Default)]
pub struct Sound {
    inner: Mutex<Inner>,
    more: Condvar,
}

#[derive(Default)]
struct Inner {
    /// It begins with DeepDive's name.
    named: bool,
    /// The microphone gave nothing at all, not even noise.
    dead: bool,
    data: Vec<u8>,
    /// How many slices were louder than the room.
    spoken: usize,
    /// Ends the words that are being made while the person talks.
    stop: Option<Arc<Stop>>,
    released: Option<Instant>,
    ended: bool,
}

impl Sound {
    pub fn add(&self, slice: &[u8], loud: bool) {
        let mut inner = self.inner.lock().unwrap();
        inner.data.extend_from_slice(slice);
        inner.spoken += loud as usize;
        drop(inner);
        self.more.notify_all();
    }
    /// The person let go of the talk key.
    pub fn release(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.released.get_or_insert_with(Instant::now);
        if let Some(s) = inner.stop.take() {
            s.now();
        }
        drop(inner);
        self.more.notify_all();
    }
    pub fn stop_at_release(&self, stop: Arc<Stop>) {
        self.inner.lock().unwrap().stop = Some(stop);
    }
    /// Waits until this much was spoken and that time has come. Gives the sound since `from` and how much was spoken by
    /// then, or nothing once the person has let go.
    pub fn more_speech(&self, from: usize, spoken: usize, not_before: Instant) -> Option<(Vec<u8>, usize)> {
        let mut inner = self.inner.lock().unwrap();
        loop {
            if inner.released.is_some() || inner.ended {
                return None;
            }
            if inner.spoken >= spoken && Instant::now() >= not_before {
                return Some((inner.data[from..].to_vec(), inner.spoken));
            }
            // Each slice of sound wakes this, 20 times a second.
            inner = self.more.wait(inner).unwrap();
        }
    }
    /// Does this only while the person has not let go, and lets nobody let go meanwhile.
    pub fn while_held(&self, what: impl FnOnce()) {
        let inner = self.inner.lock().unwrap();
        if inner.released.is_none() {
            what();
        }
    }
    pub fn released(&self) -> Option<Instant> {
        self.inner.lock().unwrap().released
    }
    pub fn wait_released(&self) {
        drop(self.more.wait_while(self.inner.lock().unwrap(), |i| i.released.is_none()).unwrap());
    }
    /// No more sound will come. Also used to give up, which makes whoever is recording stop.
    pub fn end(&self) {
        self.inner.lock().unwrap().ended = true;
        self.more.notify_all();
    }
    pub fn ended(&self) -> bool {
        self.inner.lock().unwrap().ended
    }
    /// Everything there is, once the person has let go and the recording is over.
    pub fn whole(&self) -> Vec<u8> {
        let mut inner = self.more.wait_while(self.inner.lock().unwrap(), |i| !i.ended || i.released.is_none()).unwrap();
        std::mem::take(&mut inner.data)
    }
    pub fn set_named(&self) {
        self.inner.lock().unwrap().named = true;
    }
    pub fn named(&self) -> bool {
        self.inner.lock().unwrap().named
    }
    pub fn set_dead(&self) {
        self.inner.lock().unwrap().dead = true;
    }
    pub fn dead(&self) -> bool {
        self.inner.lock().unwrap().dead
    }
    fn wake(&self) {
        drop(self.inner.lock().unwrap());
        self.more.notify_all();
    }
}

#[derive(Default)]
struct Place {
    at: usize,
    cut: bool,
}

/// Reads a `Sound` from its start while it is still being recorded.
#[implement(ISpStreamFormat)]
struct Listening {
    sound: Arc<Sound>,
    place: Arc<Mutex<Place>>,
}

pub struct Reading {
    pub stream: ISpStreamFormat,
    sound: Arc<Sound>,
    place: Arc<Mutex<Place>>,
}

impl Reading {
    pub fn new(sound: &Arc<Sound>) -> Self {
        let place = Arc::<Mutex<Place>>::default();
        Self { stream: Listening { sound: sound.clone(), place: place.clone() }.into(), sound: sound.clone(), place }
    }
    /// Lets a blocked reader go, so that reading can start again from the beginning.
    pub fn cut(&self) {
        self.place.lock().unwrap().cut = true;
        self.sound.wake();
    }
}

impl ISequentialStream_Impl for Listening_Impl {
    fn Read(&self, to: *mut c_void, count: u32, read: *mut u32) -> HRESULT {
        // A short read means the end to the recogniser, so wait for the full amount until the recording is over.
        let count = count as usize;
        let mut inner = self.sound.inner.lock().unwrap();
        let copied = loop {
            let mut place = self.place.lock().unwrap();
            if place.cut {
                break 0;
            }
            let have = inner.data.len().saturating_sub(place.at);
            if have >= count || inner.ended {
                let n = have.min(count);
                if n > 0 {
                    unsafe { std::ptr::copy_nonoverlapping(inner.data[place.at..].as_ptr(), to as *mut u8, n) };
                }
                place.at += n;
                break n;
            }
            drop(place);
            inner = self.sound.more.wait(inner).unwrap();
        };
        if !read.is_null() {
            unsafe { *read = copied as u32 };
        }
        S_OK
    }
    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
        E_NOTIMPL
    }
}

impl IStream_Impl for Listening_Impl {
    fn Seek(&self, by: i64, from: STREAM_SEEK, now: *mut u64) -> windows_core::Result<()> {
        let mut place = self.place.lock().unwrap();
        place.at = match from {
            STREAM_SEEK_SET => by.max(0) as usize,
            STREAM_SEEK_CUR => (place.at as i64 + by).max(0) as usize,
            _ => return Err(E_NOTIMPL.into()),
        };
        if !now.is_null() {
            unsafe { *now = place.at as u64 };
        }
        Ok(())
    }
    // Speech engines need nothing else.
    fn SetSize(&self, _: u64) -> windows_core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn CopyTo(&self, _: Option<&IStream>, _: u64, _: *mut u64, _: *mut u64) -> windows_core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Commit(&self, _: &STGC) -> windows_core::Result<()> {
        Ok(())
    }
    fn Revert(&self) -> windows_core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> windows_core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> windows_core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Stat(&self, _: *mut STATSTG, _: &STATFLAG) -> windows_core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Clone(&self) -> windows_core::Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}

impl ISpStreamFormat_Impl for Listening_Impl {
    fn GetFormat(&self, id: *const GUID) -> windows_core::Result<*mut WAVEFORMATEX> {
        unsafe {
            let out = CoTaskMemAlloc(size_of::<WAVEFORMATEX>()) as *mut WAVEFORMATEX;
            if out.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            out.write_unaligned(format());
            if !id.is_null() {
                // Declared as input in the bindings, but it is where the caller wants the answer.
                (id as *mut GUID).write(WAVE);
            }
            Ok(out)
        }
    }
}
