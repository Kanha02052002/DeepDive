//! The microphone, the way today's programs open it: WASAPI, the same default device that browsers and calls use, marked as
//! speech so that Windows applies whatever clean-up the device has. Windows converts to 16 kHz, 16 bit, one channel.

use crate::stream::format;
use std::collections::VecDeque;
use windows::Win32::{
    Foundation::{CloseHandle, E_ACCESSDENIED, HANDLE, WAIT_OBJECT_0},
    Media::Audio::*,
    System::{
        Com::{CoCreateInstance, CLSCTX_ALL},
        Threading::{CreateEventW, WaitForSingleObject},
    },
};
use windows_core::Interface;

/// Two seconds of room, in units of 100 ns: nothing may be lost while the name is being checked.
const ROOM: i64 = 20_000_000;

pub struct Mic {
    client: IAudioClient,
    sound: IAudioCaptureClient,
    signal: HANDLE,
    held: VecDeque<u8>,
}

impl Mic {
    pub fn open() -> Result<Self, String> {
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(why)?;
            let device = all.GetDefaultAudioEndpoint(eCapture, eConsole).map_err(|_| "No microphone is connected.".to_string())?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(why)?;
            if let Ok(c) = client.cast::<IAudioClient2>() {
                let speech = AudioClientProperties { cbSize: size_of::<AudioClientProperties>() as u32, eCategory: AudioCategory_Speech, ..Default::default() };
                let _ = c.SetClientProperties(&speech);
            }
            let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, ROOM, 0, &format(), None).map_err(why)?;
            let sound = client.GetService().map_err(why)?;
            let mic = Self { signal: CreateEventW(None, false, false, None).map_err(why)?, client, sound, held: VecDeque::new() };
            mic.client.SetEventHandle(mic.signal).map_err(why)?;
            mic.client.Start().map_err(why)?;
            Ok(mic)
        }
    }

    /// Waits until `to` is full.
    pub fn read(&mut self, to: &mut [u8]) -> Result<(), String> {
        while self.held.len() < to.len() {
            if unsafe { WaitForSingleObject(self.signal, 2000) } != WAIT_OBJECT_0 {
                return Err("The microphone stopped.".into());
            }
            unsafe { self.take() }.map_err(|_| "The microphone was unplugged or changed. Please try again.".to_string())?;
        }
        let n = to.len();
        to.iter_mut().zip(self.held.drain(..n)).for_each(|(t, b)| *t = b);
        Ok(())
    }

    unsafe fn take(&mut self) -> windows_core::Result<()> {
        while self.sound.GetNextPacketSize()? > 0 {
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
            self.sound.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            let n = frames as usize * 2;
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                self.held.extend(std::iter::repeat_n(0, n));
            } else {
                self.held.extend(std::slice::from_raw_parts(data, n));
            }
            self.sound.ReleaseBuffer(frames)?;
        }
        Ok(())
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
            let _ = CloseHandle(self.signal);
        }
    }
}

fn why(e: windows_core::Error) -> String {
    if e.code() == E_ACCESSDENIED {
        return "Windows does not let DeepDive use the microphone. Switch it on in Settings, Privacy & security, Microphone, \
                \"Let desktop apps access your microphone\"."
            .into();
    }
    format!("Windows could not open the microphone: {}. Check that one is connected and that no other program keeps it for itself.", e.message())
}
