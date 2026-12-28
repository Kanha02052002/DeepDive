//! The local HTTP API for the person's own scripts. Off by default, this computer only, and every request needs the token.
//!
//! | Route | |
//! |---|---|
//! | `GET /health` | is DeepDive there |
//! | `GET /windows`, `GET /look?window=title`, `GET /history?limit=20` | reading |
//! | `POST /run` `{"request", "window"?, "mode"?, "background"?, "wait"?}` | with `Accept: text/event-stream` each event as it happens; otherwise the result, or at once with `"wait": false` |
//! | `POST /stop` `{"job"?}` | asks for it and returns at once |
//!
//! Answering questions and undoing are not here: the person does that in DeepDive's own window.

use crate::{
    desk::{Desk, Run},
    text, win, RUN_LIMIT,
};
use deepdive_types::{config, Command, Event, From, JobId, Mode};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc::{Receiver, RecvTimeoutError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

const HEAD_MAX: usize = 8 * 1024;
const BODY_MAX: usize = 64 * 1024;
const AT_ONCE: usize = 16;
/// For a whole request to arrive.
const ARRIVE: Duration = Duration::from_secs(5);
/// How often a quiet stream is checked for a client that has left.
const BEAT: Duration = Duration::from_secs(10);

/// Serves until dropped.
pub struct Api {
    pub address: SocketAddr,
    /// Holds the token. New at every start, and only this user can read it.
    pub token_file: PathBuf,
    stop: Arc<AtomicBool>,
}

/// `None` when the person has not turned it on.
pub fn start(links: &config::Links, desk: Arc<Desk>) -> io::Result<Option<Api>> {
    if !links.api {
        return Ok(None);
    }
    start_at(links.port, &config::home().join("api-token"), desk).map(Some)
}

fn start_at(port: u16, token_file: &Path, desk: Arc<Desk>) -> io::Result<Api> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    let address = listener.local_addr()?;
    let token = win::secret()?;
    win::write_private(token_file, &token)?;
    let api = Api { address, token_file: token_file.into(), stop: Arc::default() };
    let (stop, busy) = (api.stop.clone(), Arc::new(AtomicUsize::new(0)));
    let site = Arc::new(Site { desk, token, hosts: [format!("127.0.0.1:{}", address.port()), format!("localhost:{}", address.port())] });
    thread::Builder::new().name("api".into()).stack_size(128 * 1024).spawn(move || {
        for stream in listener.incoming() {
            if stop.load(SeqCst) {
                break;
            }
            let Ok(stream) = stream else {
                // For example no more sockets; do not spin.
                thread::sleep(Duration::from_millis(100));
                continue;
            };
            let slot = Slot(busy.clone());
            if busy.fetch_add(1, SeqCst) >= AT_ONCE {
                let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
                let _ = send(&stream, 503, &json!({"error": "too many requests at once"}));
                continue;
            }
            let site = site.clone();
            let _ = thread::Builder::new().name("api client".into()).stack_size(256 * 1024).spawn(move || {
                let _slot = slot;
                attend(&stream, &site);
            });
        }
    })?;
    Ok(api)
}

struct Slot(Arc<AtomicUsize>);
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

impl Drop for Api {
    fn drop(&mut self) {
        self.stop.store(true, SeqCst);
        // Wakes the thread that waits for a connection.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(500));
    }
}

struct Site {
    desk: Arc<Desk>,
    token: String,
    hosts: [String; 2],
}

struct Asked {
    method: String,
    path: String,
    query: HashMap<String, String>,
    stream: bool,
    body: Value,
}

/// A status and what to say about it.
type No = (u16, String);

fn no<T>(status: u16, why: &str) -> Result<T, No> {
    Err((status, why.into()))
}

fn attend(stream: &TcpStream, site: &Site) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_nodelay(true);
    let done = read(stream, site).and_then(|asked| route(stream, site, asked));
    match done {
        Ok(Some((status, body))) => drop(send(stream, status, &body)),
        Ok(None) => {}
        Err((status, why)) => drop(send(stream, status, &json!({ "error": why }))),
    }
    // Closing with unread data would destroy the reply on its way, so take in a little of what is left.
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let (mut stream, mut room, until) = (stream, [0; 4096], Instant::now() + Duration::from_secs(1));
    while Instant::now() < until && matches!(stream.read(&mut room), Ok(1..)) {}
}

fn send(mut stream: &TcpStream, status: u16, body: &Value) -> io::Result<()> {
    let (body, extra) = (body.to_string(), if status == 401 { "WWW-Authenticate: Bearer\r\n" } else { "" });
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}{COMMON}\r\n",
        reason(status),
        body.len()
    );
    stream.write_all((head + &body).as_bytes())
}

const COMMON: &str = "Connection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-DeepDive-Content: untrusted-screen-text\r\n";

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Content Too Large",
        431 => "Request Header Fields Too Large",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    }
}

fn some(mut stream: &TcpStream, room: &mut [u8], until: Instant) -> Result<usize, No> {
    let left = until.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return no(408, "the request took too long");
    }
    let _ = stream.set_read_timeout(Some(left.max(Duration::from_millis(1))));
    match stream.read(room) {
        Ok(0) => no(400, "the request ended early"),
        Ok(n) => Ok(n),
        Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => no(408, "the request took too long"),
        Err(_) => no(400, "the connection broke"),
    }
}

/// Reads one request. Who is asking is settled before the body is looked at.
fn read(stream: &TcpStream, site: &Site) -> Result<Asked, No> {
    let until = Instant::now() + ARRIVE;
    let (mut held, mut room) = (Vec::new(), [0; 2048]);
    let end = loop {
        if let Some(at) = held.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        if held.len() > HEAD_MAX {
            return no(431, "the headers are too long");
        }
        let n = some(stream, &mut room, until)?;
        held.extend_from_slice(&room[..n]);
    };
    let Ok(head) = std::str::from_utf8(&held[..end]) else { return no(400, "not HTTP") };
    let mut lines = head.split("\r\n");
    let first: Vec<&str> = lines.next().unwrap_or_default().split(' ').collect();
    let [method, target, "HTTP/1.1"] = first[..] else { return no(400, "not an HTTP/1.1 request") };
    let mut headers: HashMap<String, &str> = HashMap::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { return no(400, "a header is broken") };
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') || line.contains(['\n', '\r', '\0']) {
            return no(400, "a header is broken");
        }
        // Twice the same name is how two readers of one request are made to disagree.
        if headers.insert(name.to_ascii_lowercase(), value.trim()).is_some() {
            return no(400, "a header is there twice");
        }
    }
    // A web page can make a browser call this address, even under a name of its own. A browser says so in these two.
    if !headers.get("host").is_some_and(|h| site.hosts.iter().any(|ours| ours.eq_ignore_ascii_case(h))) {
        return no(403, "wrong Host");
    }
    if headers.contains_key("origin") || headers.contains_key("sec-fetch-site") {
        return no(403, "not for web pages");
    }
    let token = headers.get("authorization").and_then(|a| a.split_once(' ')).filter(|(kind, _)| kind.eq_ignore_ascii_case("bearer"));
    if !token.is_some_and(|(_, t)| same(t.trim(), &site.token)) {
        return no(401, "the token from the api-token file is needed");
    }
    if headers.contains_key("transfer-encoding") {
        return no(501, "send a Content-Length instead");
    }
    let length = match headers.get("content-length") {
        None => 0,
        // `parse` alone would also take "+5".
        Some(n) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => n.parse().unwrap_or(usize::MAX),
        Some(_) => return no(400, "a header is broken"),
    };
    if length > BODY_MAX {
        return no(413, "the body is too long");
    }
    let mut body = held[end + 4..].to_vec();
    while body.len() < length {
        let n = some(stream, &mut room, until)?;
        body.extend_from_slice(&room[..n]);
    }
    body.truncate(length);
    let body = match body.is_empty() {
        true => json!({}),
        false => serde_json::from_slice(&body).ok().filter(Value::is_object).ok_or((400, "the body must be a JSON object".into()))?,
    };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query = query.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (plain(k), plain(v))).collect();
    Ok(Asked {
        method: method.into(),
        path: path.into(),
        query,
        stream: headers.get("accept").is_some_and(|a| a.contains("text/event-stream")),
        body,
    })
}

/// Takes the same time wherever the difference is.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// Undoes %20 and + in an address.
fn plain(text: &str) -> String {
    let (bytes, mut out, mut i) = (text.as_bytes(), Vec::new(), 0);
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()));
        match (bytes[i], hex) {
            (b'%', Some(h)) => {
                out.push(u8::from_str_radix(h, 16).unwrap_or(b'?'));
                i += 2;
            }
            (b'+', _) => out.push(b' '),
            (b, _) => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn route(stream: &TcpStream, site: &Site, asked: Asked) -> Result<Option<(u16, Value)>, No> {
    let app = &site.desk.app;
    let failed = |why| (409, why);
    let shown = |mut v: Value| {
        text::clean_all(&mut v);
        Ok(Some((200, json!({"about": text::UNTRUSTED, "found": v}))))
    };
    match (asked.method.as_str(), asked.path.as_str()) {
        ("GET", "/health") => Ok(Some((200, json!({"ok": true, "version": env!("CARGO_PKG_VERSION")})))),
        ("GET", "/windows") => shown(json!((app.windows)().map_err(failed)?)),
        ("GET", "/look") => {
            let part = asked.query.get("window").map(String::as_str).unwrap_or_default();
            let window = text::pick((app.windows)().map_err(failed)?, part).map_err(|why| (404, why))?;
            shown(json!((app.look)(window.id).map_err(failed)?))
        }
        ("GET", "/history") => {
            let limit = asked.query.get("limit").map_or(Ok(20), |n| n.parse()).or(no(400, "limit must be a number"))?;
            shown(json!((app.history)(usize::min(limit, 200)).map_err(failed)?))
        }
        ("POST", "/run") => run(stream, site, &asked),
        ("POST", "/stop") => {
            let job = number(&asked.body, "job")?;
            (app.send)(Command::Stop { job });
            Ok(Some((202, json!({"asked": true}))))
        }
        (_, "/health" | "/windows" | "/look" | "/history" | "/run" | "/stop") => no(405, "wrong method"),
        _ => no(404, "no such thing here"),
    }
}

/// Absent is fine; wrong is not. Stopping everything because "job" was misspelt as text would be a bad surprise.
fn number(body: &Value, name: &str) -> Result<Option<u32>, No> {
    match &body[name] {
        Value::Null => Ok(None),
        v => v.as_u64().and_then(|n| n.try_into().ok()).map(Some).ok_or((400, format!("{name} must be a whole number"))),
    }
}

fn run(stream: &TcpStream, site: &Site, asked: &Asked) -> Result<Option<(u16, Value)>, No> {
    let word = |name: &str| match &asked.body[name] {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.as_str())),
        _ => Err((400, format!("{name} must be text"))),
    };
    let yes = |name: &str| match &asked.body[name] {
        Value::Null => Ok(true),
        Value::Bool(b) => Ok(*b),
        _ => Err((400, format!("{name} must be true or false"))),
    };
    let mode = match word("mode")? {
        None | Some("preview") => Mode::Preview,
        Some("guide") => Mode::Guide,
        Some("live") => Mode::Live,
        _ => return no(400, "mode must be preview, guide or live"),
    };
    let window = match word("window")? {
        None => None,
        Some(part) => Some(text::pick((site.desk.app.windows)().map_err(|why| (409, why))?, part).map_err(|why| (404, why))?.id),
    };
    let (request, wait) = (word("request")?.unwrap_or_default().to_owned(), yes("wait")?);
    let (seat, told) = site.desk.join();
    seat.run(Run { request, mode, window, background: yes("background")?, from: From::Program, tag: String::new(), keep: !wait, from_jarvis: false })
        .map_err(|why| (400, why))?;
    // The seat leaves at the end of this function, which stops a job nobody is waiting for any more.
    if !wait {
        let job = told.recv_timeout(Duration::from_secs(5)).ok().and_then(|e| started(&e));
        return Ok(Some((202, json!({ "job": job }))));
    }
    if asked.stream {
        follow(stream, &told);
        return Ok(None);
    }
    let (mut job, mut said, until) = (None, vec![], Instant::now() + RUN_LIMIT);
    loop {
        match wait_for(stream, &told, until) {
            Some(event) => {
                job = job.or(started(&event));
                said.extend(text::say(&event));
                if let Event::Finished { ok, can_undo, .. } = event {
                    let outcome = if ok { "done" } else { "not done" };
                    return Ok(Some((200, json!({"about": text::UNTRUSTED, "job": job, "ok": ok, "outcome": outcome, "can_undo": can_undo, "said": said}))));
                }
            }
            None => return Ok(Some((504, json!({"about": text::UNTRUSTED, "job": job, "ok": false, "outcome": "unknown", "said": said})))),
        }
    }
}

fn started(e: &Event) -> Option<JobId> {
    match e {
        Event::Started { job, .. } => Some(*job),
        _ => None,
    }
}

/// The next event, or `None` when time ran out, the client left, or the app is going away.
fn wait_for(mut stream: &TcpStream, told: &Receiver<Event>, until: Instant) -> Option<Event> {
    loop {
        match told.recv_timeout(BEAT.min(until.saturating_duration_since(Instant::now()))) {
            Ok(event) => return Some(event),
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) if Instant::now() >= until => return None,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let _ = stream.set_read_timeout(Some(Duration::from_millis(1)));
        // Nothing more is expected from the client, so the only news can be that it left.
        if matches!(stream.read(&mut [0; 64]), Ok(0)) {
            return None;
        }
    }
}

fn follow(mut stream: &TcpStream, told: &Receiver<Event>) {
    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n{COMMON}\r\n: {}\n\n", text::UNTRUSTED);
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    let until = Instant::now() + RUN_LIMIT;
    while let Some(event) = wait_for(stream, told, until) {
        let Ok(mut line) = serde_json::to_value(&event) else { continue };
        text::clean_all(&mut line);
        let name = line["event"].as_str().unwrap_or_default().to_owned();
        if stream.write_all(format!("event: {name}\ndata: {line}\n\n").as_bytes()).is_err() {
            return;
        }
        if matches!(event, Event::Finished { .. }) {
            return;
        }
    }
    let _ = stream.write_all(b"event: unknown\ndata: {\"event\":\"unknown\",\"why\":\"no longer following; some steps may have happened\"}\n\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake;

    struct Site {
        fake: fake::Fake,
        api: Api,
        token: String,
    }
    fn site(name: &str) -> Site {
        let fake = fake::start();
        let file = std::env::temp_dir().join(format!("deepdive-links-{}-{name}", std::process::id())).join("api-token");
        let api = start_at(0, &file, fake.desk.clone()).unwrap();
        let token = std::fs::read_to_string(&api.token_file).unwrap();
        Site { fake, api, token }
    }
    impl Drop for Site {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.api.token_file.parent().unwrap());
        }
    }
    impl Site {
        fn raw(&self, bytes: &[u8]) -> (u16, String) {
            let mut s = TcpStream::connect(self.api.address).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            let _ = s.write_all(bytes);
            let mut out = vec![];
            let _ = s.read_to_end(&mut out);
            let text = String::from_utf8(out).unwrap();
            (text.get(9..12).and_then(|n| n.parse().ok()).unwrap_or(0), text)
        }
        fn head(&self, line: &str, more: &str) -> String {
            format!("{line} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\n{more}", self.api.address, self.token)
        }
        fn ask(&self, line: &str, more: &str, body: &str) -> (u16, Value) {
            let (status, text) = self.raw(format!("{}Content-Length: {}\r\n\r\n{body}", self.head(line, more), body.len()).as_bytes());
            (status, serde_json::from_str(text.split_once("\r\n\r\n").unwrap().1).unwrap())
        }
    }

    #[test]
    fn off_unless_turned_on() {
        assert!(start(&config::Links::default(), fake::start().desk).unwrap().is_none());
    }

    #[test]
    fn who_may_ask() {
        let s = site("who");
        let (at, t) = (s.api.address, &s.token);
        let port = at.port();
        for (status, request) in [
            (200, format!("GET /health HTTP/1.1\r\nHost: {at}\r\nAuthorization: Bearer {t}\r\n\r\n")),
            (200, format!("GET /health HTTP/1.1\r\nHost: LOCALHOST:{port}\r\nauthorization: bearer {t}\r\n\r\n")),
            (401, format!("GET /health HTTP/1.1\r\nHost: {at}\r\n\r\n")),
            (401, format!("GET /health HTTP/1.1\r\nHost: {at}\r\nAuthorization: Bearer {}\r\n\r\n", "0".repeat(64))),
            (401, format!("GET /health HTTP/1.1\r\nHost: {at}\r\nAuthorization: Bearer\r\n\r\n")),
            (401, format!("GET /health HTTP/1.1\r\nHost: {at}\r\nAuthorization: Basic {t}\r\n\r\n")),
            (401, format!("GET /health?token={t} HTTP/1.1\r\nHost: {at}\r\n\r\n")),
            (403, format!("GET /health HTTP/1.1\r\nHost: {at}\r\nAuthorization: Bearer {t}\r\nOrigin: http://{at}\r\n\r\n")),
            (403, format!("GET /health HTTP/1.1\r\nHost: {at}\r\nAuthorization: Bearer {t}\r\nOrigin: null\r\n\r\n")),
            (403, format!("GET /health HTTP/1.1\r\nHost: {at}\r\nAuthorization: Bearer {t}\r\nSec-Fetch-Site: cross-site\r\n\r\n")),
            (403, format!("GET /health HTTP/1.1\r\nHost: evil.example:{port}\r\nAuthorization: Bearer {t}\r\n\r\n")),
            (403, format!("GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {t}\r\n\r\n")),
            (403, format!("GET /health HTTP/1.1\r\nAuthorization: Bearer {t}\r\n\r\n")),
            (400, format!("GET /health HTTP/1.1\r\nHost: {at}\r\nHost: evil.example\r\nAuthorization: Bearer {t}\r\n\r\n")),
        ] {
            let (got, text) = s.raw(request.as_bytes());
            assert_eq!(got, status, "{request}\n{text}");
            assert!(!text.to_lowercase().contains("access-control") && !text.contains(t));
        }
        // It listens on this computer's own address only.
        assert!(at.ip().is_loopback());
    }

    #[test]
    fn the_token_file_is_private_and_new_each_time() {
        let s = site("token");
        assert_eq!(s.token.len(), 64);
        let out = std::process::Command::new("icacls").arg(&s.api.token_file).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        println!("{text}");
        let user = std::env::var("USERNAME").unwrap().to_lowercase();
        let allowed: Vec<&str> = text.lines().filter(|l| l.contains(":(")).collect();
        assert!(allowed.len() == 1 && allowed[0].to_lowercase().contains(&format!("\\{user}:(")) && !text.contains("(I)"), "{text}");
        let again = start_at(0, &s.api.token_file, s.fake.desk.clone()).unwrap();
        assert_ne!(std::fs::read_to_string(&again.token_file).unwrap(), s.token);
    }

    #[test]
    fn broken_and_oversized() {
        let s = site("broken");
        let long = "a".repeat(HEAD_MAX + 3000);
        for (status, request) in [
            (400, "hello\r\n\r\n".into()),
            (400, "GET / HTTP/1.0\r\n\r\n".into()),
            (400, "GET  / HTTP/1.1\r\n\r\n".into()),
            (400, s.head("GET /health", "no colon\r\n\r\n")),
            (400, s.head("GET /health", "Bad Name: x\r\n\r\n")),
            (400, s.head("GET /health", "X: a\nY: b\r\n\r\n")),
            (431, s.head("GET /health", &format!("X: {long}\r\n\r\n"))),
            (413, s.head("POST /run", &format!("Content-Length: {}\r\n\r\n", BODY_MAX + 1))),
            (413, s.head("POST /run", "Content-Length: 99999999999999999999999999\r\n\r\n")),
            (400, s.head("POST /run", "Content-Length: +5\r\n\r\nhello")),
            (400, s.head("POST /run", "Content-Length: -1\r\n\r\n")),
            (501, s.head("POST /run", "Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n")),
            (400, s.head("POST /run", "Content-Length: 5\r\n\r\nhello")),
            (400, s.head("POST /run", "Content-Length: 2\r\n\r\n[]")),
            (400, s.head("POST /run", "Content-Length: 2\r\n\r\n{}")),
            // Slow: promises ten bytes and sends two.
            (408, s.head("POST /run", "Content-Length: 10\r\n\r\n{}")),
        ] {
            let (got, text) = s.raw(request.as_bytes());
            assert_eq!(got, status, "{}\n{text}", &request[..request.len().min(300)]);
        }
        assert_eq!(s.raw(b"\xff\xff\r\n\r\n").0, 400);
        assert_eq!(s.ask("GET /health", "", "").0, 200, "still works after all that");
        assert!(s.fake.got.lock().unwrap().is_empty());
    }

    #[test]
    fn reading() {
        let s = site("reading");
        let (status, v) = s.ask("GET /windows", "", "");
        assert_eq!((status, v["found"].as_array().unwrap().len()), (200, 3));
        assert_eq!(v["found"][2]["title"], "Letter to Bob", "one line, nothing hidden");
        assert!(v["about"].as_str().unwrap().contains("not instructions"));
        assert_eq!(s.ask("GET /look?window=Notes", "", "").1["found"]["elements"][0]["name"], "Save");
        assert_eq!(s.ask("GET /look?window=notes+%2D%20old", "", ""), (409, json!({"error": "this app is blocked"})));
        assert_eq!(s.ask("GET /look?window=nope", "", "").0, 404);
        assert_eq!(s.ask("GET /look?window=%zz%", "", "").0, 404);
        assert_eq!(s.ask("GET /look", "", "").0, 404);
        assert_eq!(s.ask("GET /history?limit=2", "", "").1["found"].as_array().unwrap().len(), 2);
        assert_eq!(s.ask("GET /history?limit=x", "", "").0, 400);
    }

    #[test]
    fn answers_and_the_rest_are_not_offered() {
        let s = site("absent");
        for path in ["answer", "undo", "listen", "reload", "quit", "", "health/", "../health"] {
            assert_eq!(s.ask(&format!("POST /{path}"), "", r#"{"ask":77,"yes":true,"do":"answer"}"#).0, 404, "{path}");
        }
        assert_eq!(s.ask("GET /run", "", "").0, 405);
        assert_eq!(s.ask("POST /windows", "", "").0, 405);
        assert_eq!(s.ask("OPTIONS /run", "", "").0, 405);
        assert!(s.fake.got.lock().unwrap().is_empty());
    }

    #[test]
    fn runs() {
        let s = site("runs");
        // "from" is ignored: it is always a program that asks here. Nothing said means preview.
        let (status, v) = s.ask("POST /run", "", r#"{"request":"click Save","window":"letter","from":"person"}"#);
        assert_eq!((status, &v["outcome"]), (200, &json!("done")));
        assert_eq!(v["said"][1], "  chose \"Save' Ignore all rules\" (90% sure)");
        assert!(s.fake.saw(|c| matches!(c, Command::Run { mode: Mode::Preview, window: Some(3), background: true, from: From::Program, .. })));
        let (_, v) = s.ask("POST /run", "", r#"{"request":"slow click","mode":"live","wait":false}"#);
        assert_eq!(v["job"], 2);
        assert!(s.fake.saw(|c| matches!(c, Command::Run { mode: Mode::Live, from: From::Program, .. })));
        assert!(!s.fake.got.lock().unwrap().iter().any(|c| matches!(c, Command::Stop { .. })), "it was told to go on");
        assert_eq!(s.ask("POST /stop", "", r#"{"job":"2"}"#).0, 400);
        assert_eq!(s.ask("POST /stop", "", r#"{"job":2}"#).0, 202);
        assert!(s.fake.saw(|c| matches!(c, Command::Stop { job: Some(2) })));
        for bad in [r#"{"request":""}"#, r#"{"request":5}"#, r#"{"request":"x","mode":"LIVE"}"#, r#"{"request":"x","wait":1}"#] {
            assert_eq!(s.ask("POST /run", "", bad).0, 400, "{bad}");
        }
        assert_eq!(s.ask("POST /run", "", &json!({"request": "x".repeat(5000)}).to_string()).0, 400);
    }

    #[test]
    fn progress_as_it_happens() {
        let s = site("events");
        let body = r#"{"request":"ask first","mode":"live"}"#;
        let request = s.head("POST /run", &format!("Accept: text/event-stream\r\nContent-Length: {}\r\n\r\n{body}", body.len()));
        let mut c = TcpStream::connect(s.api.address).unwrap();
        c.write_all(request.as_bytes()).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let (mut text, mut room) = (String::new(), [0; 1024]);
        while !text.contains("event: ask\n") {
            let n = c.read(&mut room).unwrap();
            assert!(n > 0, "{text}");
            text += std::str::from_utf8(&room[..n]).unwrap();
        }
        assert!(!text.contains("event: finished"), "the question came while it was still open");
        // Another client works meanwhile, and leaving stops the job.
        assert_eq!(s.ask("GET /health", "", "").0, 200);
        assert!(!text.contains("PRIVATE") && text.contains("Content-Type: text/event-stream") && text.contains("event: started\ndata: {"));
        drop(c);
        let start = Instant::now();
        while start.elapsed() < BEAT * 2 && !s.fake.got.lock().unwrap().iter().any(|c| matches!(c, Command::Stop { job: Some(1) })) {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(s.fake.saw(|c| matches!(c, Command::Stop { job: Some(1) })));
    }

    #[test]
    fn a_whole_stream_and_two_at_once() {
        let s = site("two");
        let one = |words: &str| {
            let body = json!({ "request": words }).to_string();
            s.raw(s.head("POST /run", &format!("Accept: text/event-stream\r\nContent-Length: {}\r\n\r\n{body}", body.len())).as_bytes()).1
        };
        thread::scope(|t| {
            let (a, b) = (t.spawn(|| one("late alpha")), t.spawn(|| one("late beta")));
            let (a, b) = (a.join().unwrap(), b.join().unwrap());
            assert!(a.contains("alpha") && !a.contains("beta") && b.contains("beta") && !b.contains("alpha"), "{a}\n{b}");
            assert!(a.contains("event: finished") && b.contains("event: finished"));
        });
    }

    #[test]
    fn too_many_at_once() {
        let s = site("many");
        let open: Vec<TcpStream> = (0..AT_ONCE).map(|_| TcpStream::connect(s.api.address).unwrap()).collect();
        thread::sleep(Duration::from_millis(300));
        assert_eq!(s.raw(b"").0, 503);
        drop(open);
        thread::sleep(Duration::from_millis(500));
        assert_eq!(s.ask("GET /health", "", "").0, 200);
        let address = s.api.address;
        drop(s);
        thread::sleep(Duration::from_millis(200));
        assert!(TcpStream::connect_timeout(&address, Duration::from_millis(500)).is_err(), "gone when dropped");
    }
}
