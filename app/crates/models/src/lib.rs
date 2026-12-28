//! The models DeepDive can use: its own llama-server, llama.cpp, Ollama, LM Studio, Hugging Face, anything with
//! OpenAI's API, and Anthropic.
//!
//! What callers should know beyond `types::Model`:
//! - `choose`: each option is either a plain name (`Bold`) or a role, the name in quotes, and optionally a state:
//!   `button "Bold" (on)`. Give the role when it is known. Names are cleaned, shortened and quoted here.
//! - `choose` with llama.cpp (and the bundled model) asks twice, the second time with the list reversed, and reports
//!   `measured: true`. All others are asked once and only state how sure they are: `measured: false`. The caller
//!   should ask those again with the options reversed, and must not treat the number as a probability.
//! - `chat`: while waiting, `piece` is called with an empty text several times a second, so it can still return
//!   false to stop. Stopping gives `ModelError::Stopped`.

mod ask;
pub mod http;
pub mod keys;
mod server;
mod service;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod eval;

use deepdive_types::{
    config::{Config, Kind, Provider},
    Message, Model, ModelError,
};
use http::{Auth, Client};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc, Arc, Mutex, Weak,
    },
    time::{Duration, Instant},
};

#[doc(hidden)]
pub use server::Bundled;

trait Warm: Send + Sync {
    fn warm(&self);
}
impl Warm for service::Service {
    fn warm(&self) {
        self.warm()
    }
}

/// What `open` has handed out and is still in use, so `warm` can find the real thing behind a `&dyn Model`.
struct Opened {
    at: usize,
    model: Weak<dyn Warm>,
    busy: Arc<AtomicBool>,
}
static OPENED: Mutex<Vec<Opened>> = Mutex::new(Vec::new());

fn hand_out<M: Model + Warm + 'static>(model: M) -> Arc<dyn Model> {
    let model = Arc::new(model);
    let real: Arc<dyn Warm> = model.clone();
    let mut opened = OPENED.lock().unwrap();
    opened.retain(|o| o.model.strong_count() > 0);
    opened.push(Opened { at: Arc::as_ptr(&model) as usize, model: Arc::downgrade(&real), busy: Arc::default() });
    model
}

/// `name` is one of `config.models.providers`. Nothing is started or contacted until the model is first used.
pub fn open(name: &str, config: &Config) -> Result<Arc<dyn Model>, ModelError> {
    let model = open_any(name, config)?;
    if !model.skills().local && !config.models.allow_cloud {
        return Err(ModelError::Failed(format!(
            "\"{name}\" does not run on this computer, so window titles and control names would be sent to it. To allow that, turn on allow_cloud in the settings"
        )));
    }
    Ok(model)
}

/// The same for a caller that itself checks `allow_cloud` before anything from the screen is sent: a question that has
/// nothing to do with the screen may go to a model the person chose.
pub fn open_any(name: &str, config: &Config) -> Result<Arc<dyn Model>, ModelError> {
    make(name, config, false)
}

fn provider<'a>(name: &str, config: &'a Config) -> Result<&'a Provider, ModelError> {
    config.models.providers.get(name).ok_or_else(|| ModelError::Failed(format!("there is no model called \"{name}\" in the settings")))
}

/// `tell`: errors may hold the service's own words.
fn make(name: &str, config: &Config, tell: bool) -> Result<Arc<dyn Model>, ModelError> {
    let p = provider(name, config)?;
    if p.kind == Kind::Bundled {
        return Ok(hand_out(Bundled::new(p)?));
    }
    let mut service = service::Service::new(p)?;
    service.tell = tell;
    Ok(hand_out(service))
}

/// Gets a model ready when a request is probably coming, such as when the shortcut is pressed: starts or wakes a local
/// one, or connects to a cloud one. Returns at once. Sends nothing from the screen, and no key to a cloud service.
pub fn warm(model: &dyn Model) {
    let at = model as *const dyn Model as *const () as usize;
    let found = OPENED.lock().unwrap().iter().find(|o| o.at == at).and_then(|o| Some((o.model.upgrade()?, o.busy.clone())));
    let Some((model, busy)) = found else { return };
    if !busy.swap(true, SeqCst) {
        let done = busy.clone();
        let started = std::thread::Builder::new().name("warm".into()).stack_size(256 << 10).spawn(move || {
            model.warm();
            done.store(false, SeqCst);
        });
        if started.is_err() {
            busy.store(false, SeqCst);
        }
    }
}

/// What a trial of a model showed: how many milliseconds each kind of work took, or why it failed, in words for the person.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    /// Writing: plans and answers.
    pub writes: Result<u32, String>,
    /// Picking one control out of a list.
    pub picks: Result<u32, String>,
}

/// Tries a model with one short made-up request of each kind, in the form that is really used. Nothing from the screen is sent.
/// Takes up to 25 seconds, or 3 minutes for a model on this computer, which may have to be loaded first.
pub fn check(name: &str, config: &Config) -> Checked {
    match make(name, config, true) {
        Ok(model) => {
            let limit = Duration::from_secs(if model.skills().local { 180 } else { 25 });
            tried(model, limit)
        }
        Err(e) => Checked { writes: Err(e.to_string()), picks: Err(e.to_string()) },
    }
}

fn tried(model: Arc<dyn Model>, limit: Duration) -> Checked {
    let start = Instant::now();
    let until = start + limit;
    // Threads that nobody waits for: one that hangs ends at its own limit, after the person has had an answer.
    let begin = |work: Box<dyn FnOnce() -> Result<(), String> + Send>| {
        let (tell, told) = mpsc::channel();
        let _ = std::thread::Builder::new().name("check".into()).spawn(move || tell.send(work().map(|()| start.elapsed().as_millis() as u32)));
        told
    };
    let slow = move || format!("it did not answer within {} seconds", limit.as_secs().max(1));
    let writer = model.clone();
    let writes = begin(Box::new(move || {
        let ask = Message { role: "user".into(), content: "Answer with one word: what colour is a clear sky by day?".into(), ..Message::default() };
        match writer.chat(&[ask], 300, &mut |_| Instant::now() < until) {
            Ok(text) if text.trim().is_empty() => Err("it answered with nothing".into()),
            Ok(_) => Ok(()),
            Err(ModelError::Stopped) => Err(slow()),
            Err(e) => Err(e.to_string()),
        }
    }));
    let picks = begin(Box::new(move || {
        // The right one is in the middle, so always taking the first or the last does not pass.
        let options = ["Save", "Print", "Close"];
        let names = options.map(|o| format!("button \"{o}\""));
        match model.choose("print this page", "Notes", &names).map_err(|e| e.to_string())?.index {
            Some(1) => Ok(()),
            Some(i) => Err(format!("it picked the wrong control: \"{}\" when asked to print, with \"Print\" on the list", options.get(i).unwrap_or(&"?"))),
            None => Err("it said that nothing fits when asked to print, with \"Print\" on the list".into()),
        }
    }));
    let wait = |told: mpsc::Receiver<Result<u32, String>>| match told.recv_timeout(until.saturating_duration_since(Instant::now())) {
        Ok(end) => end,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(slow()),
        Err(_) => Err("the test could not be run".into()),
    };
    Checked { writes: wait(writes), picks: wait(picks) }
}

/// One model that a provider has.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub id: String,
    pub free: bool,
    /// Can write text. The others can only pick controls.
    pub writes: bool,
}

/// What this provider has right now, sorted by name, within 10 seconds. A model need not be chosen yet, and OpenRouter
/// needs no key for this. Nothing about the person is sent, so it works without `allow_cloud`.
pub fn offered(name: &str, config: &Config) -> Result<Vec<Offer>, String> {
    let mut p = provider(name, config).map_err(|e| e.to_string())?.clone();
    match p.kind {
        Kind::Bundled => return Err("DeepDive's own model has no list to choose from".into()),
        Kind::OpenJarvis => return Err("the models of OpenJarvis cannot be listed here".into()),
        _ => {}
    }
    // Some services are not opened without a model, but here one is still to be chosen.
    if p.model.trim().is_empty() {
        p.model = "-".into();
    }
    service::Service::keyless(&p).map_err(|e| e.to_string())?.offered()
}

/// A model server that is running on this computer.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub kind: Kind,
    pub url: String,
    pub models: Vec<String>,
}

/// Looks at the usual ports of Ollama, LM Studio and llama.cpp, all at once, for at most 300 ms.
pub fn found() -> Vec<Found> {
    let at = |kind, port: u16| (kind, format!("http://127.0.0.1:{port}"));
    found_at(&[at(Kind::Ollama, 11434), at(Kind::LmStudio, 1234), at(Kind::LlamaCpp, 8080), at(Kind::LlamaCpp, 9931)])
}

#[doc(hidden)]
pub fn found_at(places: &[(Kind, String)]) -> Vec<Found> {
    let look = |kind: Kind, url: &str| -> Option<Found> {
        let path = if kind == Kind::Ollama { "/api/tags" } else { "/v1/models" };
        let answer = Client::new(url, Auth::None).ok()?.get(path).limit(Duration::from_millis(270)).send().ok()?;
        let j = answer.json().filter(|_| answer.ok())?;
        // Port 8080 is popular; llama.cpp says that it is llama.cpp.
        let right = match kind {
            Kind::Ollama => j["models"].is_array(),
            Kind::LlamaCpp => j["data"][0]["owned_by"] == "llamacpp",
            _ => j["data"].is_array(),
        };
        right.then(|| Found { kind, url: url.into(), models: service::listed(kind, &j) })
    };
    std::thread::scope(|s| {
        let all: Vec<_> = places.iter().map(|(kind, url)| s.spawn(move || look(*kind, url))).collect();
        all.into_iter().filter_map(|t| t.join().ok()?).collect()
    })
}
