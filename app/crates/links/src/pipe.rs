//! A named pipe that can be read and written at the same time and closed from another thread.
//! Ordinary handles cannot: Windows makes a write wait until a blocked read on the same handle ends.

use crate::win::{self, OnlyMe, Owned};
use std::{io, path::PathBuf, sync::Arc, time::Duration};
use windows::{
    core::{Result as WinResult, HSTRING},
    Win32::{
        Foundation::{
            ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE,
            WAIT_OBJECT_0,
        },
        Storage::FileSystem::{
            CreateFileW, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE,
            OPEN_EXISTING, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
        },
        System::{
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, WaitNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES,
            },
            Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE},
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        },
    },
};

pub struct Pipe {
    handle: Owned,
    closed: Owned,
}

fn event() -> io::Result<Owned> {
    Ok(Owned(unsafe { CreateEventW(None, true, false, None)? }))
}

impl Pipe {
    /// A waiting end. `first` fails when anyone already has a pipe with this name.
    pub fn listen(name: &str, first: bool) -> io::Result<Self> {
        let me = OnlyMe::new()?;
        let mut open = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
        if first {
            open |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        let handle = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(name),
                open,
                PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                4096,
                4096,
                0,
                Some(&me.attributes()),
            )
        };
        if handle.is_invalid() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { handle: Owned(handle), closed: event()? })
    }

    /// Waits for someone to connect.
    pub fn accept(&self) -> io::Result<()> {
        match self.finish(None, |o| unsafe { ConnectNamedPipe(self.handle.0, Some(o)) }) {
            Err(e) if is(&e, ERROR_PIPE_CONNECTED.0) => Ok(()),
            other => other.map(drop),
        }
    }

    /// The program file at the other end, for a pipe that was listened on.
    pub fn who(&self) -> io::Result<PathBuf> {
        let mut pid = 0;
        unsafe { GetNamedPipeClientProcessId(self.handle.0, &mut pid)? };
        win::program(pid)
    }

    pub fn connect(name: &str) -> io::Result<Self> {
        let wide = HSTRING::from(name);
        let open = || unsafe {
            CreateFileW(
                &wide,
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                // The other end may learn who we are but not act as us.
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                None,
            )
        };
        let handle = match open() {
            Err(e) if e.code() == ERROR_PIPE_BUSY.to_hresult() => {
                let _ = unsafe { WaitNamedPipeW(&wide, 2000) };
                open()?
            }
            other => other?,
        };
        let pipe = Self { handle: Owned(handle), closed: event()? };
        if win::owner(pipe.handle.0)? != win::my_sid()? {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the pipe belongs to another user"));
        }
        Ok(pipe)
    }

    #[cfg(test)]
    pub fn raw(&self) -> windows::Win32::Foundation::HANDLE {
        self.handle.0
    }

    /// Ends every read and write on this end, now and later.
    pub fn close(&self) {
        let _ = unsafe { SetEvent(self.closed.0) };
    }

    fn finish(&self, limit: Option<Duration>, start: impl FnOnce(*mut OVERLAPPED) -> WinResult<()>) -> io::Result<usize> {
        let done = event()?;
        let mut o = OVERLAPPED { hEvent: done.0, ..Default::default() };
        let mut moved = 0;
        if let Err(e) = start(&mut o) {
            if e.code() != ERROR_IO_PENDING.to_hresult() {
                return Err(e.into());
            }
        }
        let limit = limit.map_or(INFINITE, |d| d.as_millis().min(u32::MAX as u128 - 1) as u32);
        let woke = unsafe { WaitForMultipleObjects(&[self.closed.0, done.0], false, limit) };
        unsafe {
            if woke.0 == WAIT_OBJECT_0.0 + 1 {
                GetOverlappedResult(self.handle.0, &o, &mut moved, false)?;
                return Ok(moved as usize);
            }
            // `o` and the buffer must outlive the operation, so wait until Windows has let go of them.
            let _ = CancelIoEx(self.handle.0, Some(&o));
            let late = GetOverlappedResult(self.handle.0, &o, &mut moved, true);
            if woke == WAIT_OBJECT_0 {
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            // It may have finished just as time ran out.
            late.map(|_| moved as usize).map_err(|_| io::ErrorKind::TimedOut.into())
        }
    }

    pub fn write(&self, mut bytes: &[u8], limit: Duration) -> io::Result<()> {
        while !bytes.is_empty() {
            let n = self.finish(Some(limit), |o| unsafe { WriteFile(self.handle.0, Some(bytes), None, Some(o)) })?;
            bytes = &bytes[n..];
        }
        Ok(())
    }

    /// 0 means the other end has gone.
    fn read(&self, room: &mut [u8], limit: Option<Duration>) -> io::Result<usize> {
        match self.finish(limit, |o| unsafe { ReadFile(self.handle.0, Some(room), None, Some(o)) }) {
            Err(e) if is(&e, ERROR_BROKEN_PIPE.0) => Ok(0),
            other => other,
        }
    }
}

/// `windows::core::Error` arrives in `io::Error` as an HRESULT, `last_os_error` as a plain number.
fn is(e: &io::Error, code: u32) -> bool {
    e.raw_os_error().is_some_and(|c| c as u32 == code || c as u32 == 0x8007_0000 | code)
}

/// Splits what arrives into lines.
pub struct Lines {
    pipe: Arc<Pipe>,
    held: Vec<u8>,
    max: usize,
}

impl Lines {
    pub fn new(pipe: Arc<Pipe>, max: usize) -> Self {
        Self { pipe, held: Vec::new(), max }
    }

    /// `None` at the end. A line longer than the limit is `InvalidData`, and nothing after it can be read.
    pub fn next(&mut self, limit: Option<Duration>) -> io::Result<Option<Vec<u8>>> {
        let mut seen = 0;
        loop {
            if let Some(at) = self.held[seen..].iter().position(|b| *b == b'\n') {
                let mut line: Vec<u8> = self.held.drain(..=seen + at).collect();
                line.pop();
                return Ok(Some(line));
            }
            seen = self.held.len();
            if seen > self.max {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
            }
            let mut room = [0; 4096];
            match self.pipe.read(&mut room, limit)? {
                0 => return Ok(None),
                n => self.held.extend_from_slice(&room[..n]),
            }
        }
    }
}
