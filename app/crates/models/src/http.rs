//! A small HTTP client on WinHTTP: JSON requests, line-by-line streaming, and cancel from another thread.
//!
//! - A `Client` belongs to one address and never sends anything elsewhere: redirects are errors, not followed.
//! - Plain http is accepted only for this computer, and then no proxy is used. Everything else needs https.
//! - Connections stay open between requests, so only the first one pays for connecting.
//! - WinHTTP runs in its asynchronous mode and the calling thread sleeps until it reports back. That is what makes
//!   cancelling safe: Microsoft warns against closing a synchronous handle while another thread is using it.

use crate::keys::{self, Secret};
use serde_json::Value;
use std::{
    ffi::c_void,
    fmt,
    net::{Ipv4Addr, Ipv6Addr},
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, Ordering::SeqCst},
        Arc, Condvar, Mutex, OnceLock, Weak,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{Foundation::GetLastError, Networking::WinHttp::*},
};

const MOST_BODY: usize = 8 << 20;
const MOST_LINE: usize = 1 << 20;
const BEAT: Duration = Duration::from_millis(150);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The address cannot be used; says why.
    Address(&'static str),
    /// Nothing answers at that address.
    NoAnswer,
    /// The name could not be looked up, usually because there is no internet connection.
    Offline,
    /// The secure connection could not be trusted.
    Untrusted,
    /// The server wanted to send us somewhere else.
    Redirect,
    /// The connection ended before the answer did.
    Broken,
    Timeout,
    Stopped,
    TooBig,
    /// The name of a key that is not saved.
    NoKey(String),
    /// Any other WinHTTP error number.
    Other(u32),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Address(why) => write!(f, "this address cannot be used: {why}"),
            Self::NoAnswer => write!(f, "nothing answers at that address"),
            Self::Offline => write!(f, "that address could not be found; check the internet connection"),
            Self::Untrusted => write!(f, "the secure connection could not be trusted"),
            Self::Redirect => write!(f, "the server tried to redirect to another address, which is not followed"),
            Self::Broken => write!(f, "the connection ended too early"),
            Self::Timeout => write!(f, "no answer in time"),
            Self::Stopped => write!(f, "stopped"),
            Self::TooBig => write!(f, "the answer was too large"),
            Self::NoKey(name) => write!(f, "there is no saved key called \"{name}\""),
            Self::Other(code) => write!(f, "network error {code}"),
        }
    }
}
impl std::error::Error for Error {}

fn error(code: u32) -> Error {
    match code {
        12002 => Error::Timeout,
        12005 | 12006 => Error::Address("it is not a web address"),
        12007 => Error::Offline,
        12017 => Error::Stopped,
        12029 => Error::NoAnswer,
        12030 | 12152 => Error::Broken,
        12037 | 12038 | 12044 | 12045 | 12057 | 12157 | 12169 | 12170 | 12175 | 12179 => Error::Untrusted,
        other => Error::Other(other),
    }
}

/// `windows` wraps the number in an HRESULT; the low half is the WinHTTP one.
fn failed(e: windows::core::Error) -> Error {
    error(e.code().0 as u32 & 0xffff)
}

/// Stops requests from another thread. Clones share the same switch, and it stays on once used.
#[derive(Clone, Default)]
pub struct Cancel(Arc<Switch>);

#[derive(Default)]
struct Switch {
    on: AtomicBool,
    waiting: Mutex<Vec<Weak<Op>>>,
}

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn stop(&self) {
        self.0.on.store(true, SeqCst);
        for op in self.0.waiting.lock().unwrap().drain(..).filter_map(|o| o.upgrade()) {
            // Taking the lock means the waiting thread is either asleep or has yet to look at the switch.
            let _said = op.said.lock().unwrap();
            op.wake.notify_all();
        }
    }
    pub fn stopped(&self) -> bool {
        self.0.on.load(SeqCst)
    }
    fn watch(&self, op: &Arc<Op>) {
        let mut waiting = self.0.waiting.lock().unwrap();
        waiting.retain(|o| o.strong_count() > 0);
        waiting.push(Arc::downgrade(op));
    }
}

/// How a request proves who it is from. The key is read just before each request and is not kept.
#[derive(Clone, Debug)]
pub enum Auth {
    None,
    /// `Authorization: Bearer <key>`, with the key saved under this name.
    Bearer(String),
    /// The key saved under the second name, in a header of the first name.
    Header(&'static str, String),
    /// A key made for this run only, never saved.
    #[doc(hidden)]
    Once(Arc<Secret>),
}

#[derive(Debug, PartialEq, Eq)]
struct Address {
    host: String,
    port: u16,
    tls: bool,
    local: bool,
    path: String,
}

fn parse(url: &str) -> Result<Address, Error> {
    let bad = Error::Address;
    let (scheme, rest) = url.trim().split_once("://").ok_or(bad("it must start with https://"))?;
    let tls = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        _ => return Err(bad("it must start with https://")),
    };
    if rest.chars().any(|c| c.is_control() || c.is_whitespace() || matches!(c, '@' | '?' | '#' | '\\')) {
        return Err(bad("it may hold only a server name, a port and a path"));
    }
    let (place, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (host, port) = match place.strip_prefix('[') {
        Some(v6) => {
            let (host, after) = v6.split_once(']').ok_or(bad("the server name is not valid"))?;
            host.parse::<Ipv6Addr>().map_err(|_| bad("the server name is not valid"))?;
            match after {
                "" => (format!("[{host}]"), None),
                _ => (format!("[{host}]"), Some(after.strip_prefix(':').ok_or(bad("the port is not valid"))?)),
            }
        }
        None => match place.split_once(':') {
            Some((host, port)) => (host.to_ascii_lowercase(), Some(port)),
            None => (place.to_ascii_lowercase(), None),
        },
    };
    if host.is_empty() || !host.starts_with('[') && !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')) {
        return Err(bad("the server name is not valid"));
    }
    let port = match port {
        None if tls => 443,
        None => 80,
        Some(p) => p.parse().ok().filter(|p| *p > 0).ok_or(bad("the port is not valid"))?,
    };
    // Written as a number, so the name cannot be pointed elsewhere and there is no wait for IPv6 to fail first.
    let host = if host == "localhost" { "127.0.0.1".into() } else { host };
    let local = host.parse::<Ipv4Addr>().is_ok_and(|a| a.is_loopback())
        || host.trim_matches(['[', ']']).parse::<Ipv6Addr>().is_ok_and(|a| a.is_loopback());
    if !tls && !local {
        return Err(bad("anything that is not on this computer needs https"));
    }
    Ok(Address { host, port, tls, local, path: path.trim_end_matches('/').into() })
}

struct Handle(*mut c_void);
// WinHTTP handles may be used from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// One session for this computer (no proxy) and one for everywhere else (Windows' own proxy settings).
/// Connections are pooled per session, so these live as long as the program.
fn session(local: bool) -> Result<&'static Handle, Error> {
    static SESSIONS: [OnceLock<Handle>; 2] = [OnceLock::new(), OnceLock::new()];
    let slot = &SESSIONS[local as usize];
    if slot.get().is_none() {
        let access = if local { WINHTTP_ACCESS_TYPE_NO_PROXY } else { WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY };
        unsafe {
            let raw = WinHttpOpen(w!("DeepDive"), access, PCWSTR::null(), PCWSTR::null(), WINHTTP_FLAG_ASYNC);
            if raw.is_null() {
                return Err(error(GetLastError().0));
            }
            let handle = Handle(raw);
            // Windows 10 has no TLS 1.3 here; then only 1.2.
            if option(raw, WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3).is_err() {
                option(raw, WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2)?;
            }
            WinHttpSetStatusCallback(raw, Some(report), REPORTS, 0);
            let _ = slot.set(handle);
        }
    }
    slot.get().ok_or(Error::Other(0))
}

unsafe fn option(handle: *mut c_void, which: u32, value: u32) -> Result<(), Error> {
    WinHttpSetOption(Some(handle), which, Some(&value.to_ne_bytes())).map_err(failed)
}

/// What WinHTTP last said about one request.
#[derive(Default)]
struct Op {
    said: Mutex<Said>,
    wake: Condvar,
}
#[derive(Default)]
struct Said {
    /// The number is a byte count where one applies.
    done: Option<Result<u32, u32>>,
    /// There is a connection, and from now on the server may have seen the request. Reported long before "sent", which WinHTTP holds back until the answer starts.
    connected: bool,
    closed: bool,
}

const REPORTS: u32 = WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE
    | WINHTTP_CALLBACK_STATUS_SENDING_REQUEST
    | WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE
    | WINHTTP_CALLBACK_STATUS_DATA_AVAILABLE
    | WINHTTP_CALLBACK_STATUS_READ_COMPLETE
    | WINHTTP_CALLBACK_STATUS_REQUEST_ERROR
    | WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING;

unsafe extern "system" fn report(_: *mut c_void, context: usize, status: u32, info: *mut c_void, length: u32) {
    if context == 0 {
        return;
    }
    // `Request::drop` keeps this alive until HANDLE_CLOSING, which is always the last report.
    let op = &*(context as *const Op);
    let mut said = op.said.lock().unwrap();
    match status {
        WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE | WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE => said.done = Some(Ok(0)),
        WINHTTP_CALLBACK_STATUS_DATA_AVAILABLE => said.done = Some(Ok(*(info as *const u32))),
        WINHTTP_CALLBACK_STATUS_READ_COMPLETE => said.done = Some(Ok(length)),
        WINHTTP_CALLBACK_STATUS_REQUEST_ERROR => said.done = Some(Err((*(info as *const WINHTTP_ASYNC_RESULT)).dwError)),
        WINHTTP_CALLBACK_STATUS_SENDING_REQUEST => said.connected = true,
        WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING => said.closed = true,
        _ => return,
    }
    // Still holding the lock: once `closed` can be seen, `op` may be gone.
    op.wake.notify_all();
}

/// Called now and then while waiting; returning false gives up.
pub type Beat<'a> = &'a mut dyn FnMut() -> bool;

fn again<'a>(beat: &'a mut Option<Beat>) -> Option<Beat<'a>> {
    beat.as_mut().map(|b| &mut **b as Beat)
}

struct Request {
    handle: Option<Handle>,
    op: Arc<Op>,
    /// Both are read or written by WinHTTP in the background, so they must outlive the handle.
    body: Vec<u8>,
    buffer: Vec<u8>,
    cancel: Cancel,
    /// Longest silence allowed.
    limit: Duration,
    /// When to stop hoping for a connection.
    connect_by: Instant,
}

impl Drop for Request {
    fn drop(&mut self) {
        self.handle = None;
        let said = self.op.said.lock().unwrap();
        let (said, late) = self.op.wake.wait_timeout_while(said, Duration::from_secs(5), |s| !s.closed).unwrap();
        drop(said);
        if late.timed_out() {
            // Should not happen. Leaking is safe; freeing memory WinHTTP may still write to is not.
            std::mem::forget((self.op.clone(), std::mem::take(&mut self.body), std::mem::take(&mut self.buffer)));
        }
    }
}

impl Request {
    fn raw(&self) -> *mut c_void {
        self.handle.as_ref().map_or(null_mut(), |h| h.0)
    }

    /// Starts one step and sleeps until WinHTTP has finished it. After an error the request must be dropped.
    fn step(&self, until: Instant, mut beat: Option<Beat>, start: impl FnOnce() -> windows::core::Result<()>) -> Result<u32, Error> {
        self.op.said.lock().unwrap().done = None;
        start().map_err(failed)?;
        let mut said = self.op.said.lock().unwrap();
        loop {
            if self.cancel.stopped() {
                return Err(Error::Stopped);
            }
            if let Some(done) = said.done.take() {
                return done.map_err(error);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout);
            }
            let mut nap = if beat.is_some() { left.min(BEAT) } else { left };
            if !said.connected {
                let left = self.connect_by.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(Error::NoAnswer);
                }
                nap = nap.min(left);
            }
            let (back, slept) = self.op.wake.wait_timeout(said, nap).unwrap();
            said = back;
            if let (true, None, Some(beat)) = (slept.timed_out(), said.done, beat.as_mut()) {
                drop(said);
                if !beat() {
                    return Err(Error::Stopped);
                }
                said = self.op.said.lock().unwrap();
            }
        }
    }

    /// The next bytes, as soon as there are any; empty at the end.
    fn read(&mut self, until: Instant, mut beat: Option<Beat>) -> Result<&[u8], Error> {
        let raw = self.raw();
        // Asking first means a slow stream hands over each piece at once instead of filling the buffer.
        let ready = self.step(until, again(&mut beat), || unsafe { WinHttpQueryDataAvailable(raw, null_mut()) })?;
        if ready == 0 {
            return Ok(&[]);
        }
        let (into, size) = (self.buffer.as_mut_ptr() as *mut c_void, ready.min(self.buffer.len() as u32));
        let got = self.step(until, beat, || unsafe { WinHttpReadData(raw, into, size, null_mut()) })?;
        Ok(&self.buffer[..got as usize])
    }

    fn number(&self, what: u32) -> Option<u32> {
        let (mut value, mut size) = (0u32, 4u32);
        unsafe {
            let into = Some(&mut value as *mut u32 as *mut c_void);
            WinHttpQueryHeaders(self.raw(), what | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), into, &mut size, null_mut()).ok()?;
        }
        Some(value)
    }

    fn text(&self, what: u32) -> Option<String> {
        let (mut value, mut size) = ([0u16; 64], 128u32);
        unsafe { WinHttpQueryHeaders(self.raw(), what, PCWSTR::null(), Some(value.as_mut_ptr() as *mut c_void), &mut size, null_mut()).ok()? };
        Some(String::from_utf16_lossy(&value[..size as usize / 2]))
    }
}

/// Talks to one address. Cheap to clone; clones share their connections.
#[derive(Clone)]
pub struct Client(Arc<Site>);

struct Site {
    address: Address,
    auth: Auth,
    connect: Handle,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Client({})", self.place())
    }
}

impl Client {
    /// `url` is the server and an optional path that comes before every request's own path.
    pub fn new(url: &str, auth: Auth) -> Result<Self, Error> {
        let address = parse(url)?;
        let connect = unsafe {
            let raw = WinHttpConnect(session(address.local)?.0, &HSTRING::from(&address.host), address.port, 0);
            if raw.is_null() {
                return Err(error(GetLastError().0));
            }
            Handle(raw)
        };
        Ok(Self(Arc::new(Site { address, auth, connect })))
    }

    /// True when the server is on this computer.
    pub fn local(&self) -> bool {
        self.0.address.local
    }

    /// Server name and port, for messages. Never holds a key.
    pub fn place(&self) -> String {
        let a = &self.0.address;
        match (a.tls, a.port) {
            (true, 443) => a.host.clone(),
            _ => format!("{}:{}", a.host, a.port),
        }
    }

    /// The key that goes with requests, so that it can be kept out of messages.
    pub(crate) fn key(&self) -> Option<Arc<Secret>> {
        match &self.0.auth {
            Auth::None => None,
            Auth::Bearer(name) | Auth::Header(_, name) => keys::read(name).map(Arc::new),
            Auth::Once(key) => Some(key.clone()),
        }
    }

    fn call(&self, method: PCWSTR, path: &str) -> Call<'_> {
        Call { client: self, method, path: path.into(), body: Vec::new(), headers: String::new(), limit: Duration::from_secs(30), cancel: Cancel::new(), bare: false, resend: true }
    }

    pub fn get(&self, path: &str) -> Call<'_> {
        self.call(w!("GET"), path)
    }

    pub fn post(&self, path: &str, body: &Value) -> Call<'_> {
        let mut call = self.call(w!("POST"), path).header("Content-Type", "application/json");
        call.body = body.to_string().into_bytes();
        call.resend = false;
        call
    }

    /// Opens a connection and leaves it ready for the next request. Sends no key and nothing else.
    pub fn connect(&self) {
        let _ = Call { bare: true, limit: Duration::from_secs(10), ..self.call(w!("HEAD"), "/") }.send();
    }
}

pub struct Call<'a> {
    client: &'a Client,
    method: PCWSTR,
    path: String,
    body: Vec<u8>,
    headers: String,
    limit: Duration,
    cancel: Cancel,
    bare: bool,
    resend: bool,
}

pub struct Answer {
    pub status: u16,
    /// Seconds the server asked us to wait, from `Retry-After`.
    pub retry_after: Option<u32>,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn json(&self) -> Option<Value> {
        serde_json::from_slice(&self.body).ok()
    }
}

impl Call<'_> {
    /// `value` must not be a key; keys go through `Auth`.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        assert!(!name.contains(['\r', '\n', ':']) && !value.contains(['\r', '\n']), "a header may not hold a line break");
        self.headers += &format!("{name}: {value}\r\n");
        self
    }
    /// For `send`, the whole time allowed. For `stream`, the longest silence.
    pub fn limit(mut self, limit: Duration) -> Self {
        self.limit = limit;
        self
    }
    /// Leaves the key out, for what anybody may ask.
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }
    pub fn cancel(mut self, cancel: &Cancel) -> Self {
        self.cancel = cancel.clone();
        self
    }

    /// Allows a POST to be sent again when the connection breaks after the server may have read it. Only for requests that
    /// do no harm twice: no tools, no cost. GET is always allowed to.
    pub fn resend(mut self) -> Self {
        self.resend = true;
        self
    }

    pub fn send(self) -> Result<Answer, Error> {
        let until = Instant::now() + self.limit;
        self.open(None)?.rest(until)
    }

    /// Returns once the server has started answering.
    pub fn stream(self, beat: Beat) -> Result<Stream, Error> {
        self.open(Some(beat))
    }

    fn open(self, mut beat: Option<Beat>) -> Result<Stream, Error> {
        let op = Arc::new(Op::default());
        let first = self.once(op.clone(), again(&mut beat));
        // A kept-open connection may have been closed by the server a moment ago.
        let unsent = || !op.said.lock().unwrap().connected;
        if matches!(first, Err(Error::Broken)) && (self.resend || unsent()) { self.once(Arc::default(), beat) } else { first }
    }

    fn once(&self, op: Arc<Op>, mut beat: Option<Beat>) -> Result<Stream, Error> {
        let (site, until) = (&self.client.0, Instant::now() + self.limit);
        let a = &site.address;
        if !self.path.starts_with('/') || self.path.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(Error::Address("the path is not valid"));
        }
        let mut headers = self.headers.clone();
        let saved = |name: &String| keys::read(name).ok_or_else(|| Error::NoKey(name.clone()));
        match &site.auth {
            Auth::None => {}
            _ if self.bare => {}
            Auth::Bearer(name) => headers += &format!("Authorization: Bearer {}\r\n", saved(name)?.text()),
            Auth::Header(header, name) => headers += &format!("{header}: {}\r\n", saved(name)?.text()),
            Auth::Once(key) => headers += &format!("Authorization: Bearer {}\r\n", key.text()),
        }
        let headers: Vec<u16> = headers.encode_utf16().collect();
        let context = Arc::as_ptr(&op) as usize;
        // Windows accepts for a program on this computer at once, however busy that program is. When nothing is there,
        // WinHTTP would try for two seconds before saying so.
        let connect_by = Instant::now() + Duration::from_millis(if a.local { 1000 } else { 10_000 });
        let request = unsafe {
            let path = HSTRING::from(format!("{}{}", a.path, self.path));
            let flags = if a.tls { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
            let raw = WinHttpOpenRequest(site.connect.0, self.method, &path, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags);
            if raw.is_null() {
                return Err(error(GetLastError().0));
            }
            let handle = Handle(raw);
            WinHttpSetOption(Some(raw), WINHTTP_OPTION_CONTEXT_VALUE, Some(&context.to_ne_bytes())).map_err(failed)?;
            Request { handle: Some(handle), op, body: self.body.clone(), buffer: vec![0; 16 << 10], cancel: self.cancel.clone(), limit: self.limit, connect_by }
        };
        self.cancel.watch(&request.op);
        let raw = request.raw();
        unsafe {
            option(raw, WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION)?;
            let limit = self.limit.as_millis().clamp(1, i32::MAX as u128) as i32;
            WinHttpSetTimeouts(raw, 10_000, 10_000, limit, limit).map_err(failed)?;
            option(raw, WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, limit as u32)?;
        }
        let body = if request.body.is_empty() { None } else { Some(request.body.as_ptr() as *const c_void) };
        let size = request.body.len() as u32;
        let head = if headers.is_empty() { None } else { Some(&headers[..]) };
        request.step(until, again(&mut beat), || unsafe { WinHttpSendRequest(raw, head, body, size, size, context) })?;
        request.step(until, beat, || unsafe { WinHttpReceiveResponse(raw, null_mut()) })?;
        let status = request.number(WINHTTP_QUERY_STATUS_CODE).unwrap_or(0) as u16;
        if (300..400).contains(&status) {
            return Err(Error::Redirect);
        }
        let retry_after = request.text(WINHTTP_QUERY_RETRY_AFTER).and_then(|t| t.trim().parse().ok());
        Ok(Stream { status, retry_after, request, held: Vec::new(), looked: 0, ended: false })
    }
}

/// An answer that is still arriving. Dropping it ends the request.
pub struct Stream {
    pub status: u16,
    pub retry_after: Option<u32>,
    request: Request,
    /// Bytes not yet handed out. Kept as bytes because a chunk may end in the middle of a letter.
    held: Vec<u8>,
    looked: usize,
    ended: bool,
}

impl Stream {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The next line without its line ending, or `None` at the end.
    pub fn line(&mut self, beat: Beat) -> Result<Option<String>, Error> {
        loop {
            if let Some(at) = self.held[self.looked..].iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.held.drain(..self.looked + at + 1).collect();
                self.looked = 0;
                return Ok(Some(String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).into()));
            }
            self.looked = self.held.len();
            if self.ended {
                self.looked = 0;
                let last = std::mem::take(&mut self.held);
                return Ok(if last.is_empty() { None } else { Some(String::from_utf8_lossy(&last).into()) });
            }
            if self.held.len() > MOST_LINE {
                return Err(Error::TooBig);
            }
            let until = Instant::now() + self.request.limit;
            let got = self.request.read(until, Some(&mut *beat))?;
            self.ended = got.is_empty();
            self.held.extend_from_slice(got);
        }
    }

    /// Everything that is left, for answers that are not streams, such as errors.
    pub fn rest(mut self, until: Instant) -> Result<Answer, Error> {
        loop {
            let got = self.request.read(until, None)?;
            if got.is_empty() {
                return Ok(Answer { status: self.status, retry_after: self.retry_after, body: self.held });
            }
            self.held.extend_from_slice(got);
            if self.held.len() > MOST_BODY {
                return Err(Error::TooBig);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let ok = |u: &str| parse(u).unwrap();
        assert_eq!(ok("http://localhost:11434/"), Address { host: "127.0.0.1".into(), port: 11434, tls: false, local: true, path: "".into() });
        assert_eq!(ok("https://router.huggingface.co/v1").path, "/v1");
        assert!(ok("http://[::1]:8080").local && ok("http://127.0.0.9").local && !ok("https://example.com").local);
        for bad in [
            "http://example.com", "http://192.168.1.5:11434", "http://127.0.0.1.evil.com", "http://localhost@evil.com",
            "http://localhost.evil.com", "http://evil.com/localhost", "http://127.0.0.1:80@evil.com", "http://127.1",
            "http://2130706433", "http://0.0.0.0:1", "ftp://localhost", "localhost:11434", "https://", "https://a b.com", "https://a.com:0",
            "https://a.com:99999", "https://user:secret@a.com", "https://a.com/?key=secret", "https://a.com\\@b.com", "http://[::1", "http://[::2]",
            "https://a.com/\r\nX: y",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn error_numbers() {
        assert_eq!(error(12007), Error::Offline);
        assert_eq!(error(12029), Error::NoAnswer);
        assert_eq!(error(12175), Error::Untrusted);
        assert_eq!(error(5), Error::Other(5));
    }
}
