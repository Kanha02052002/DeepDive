//! The llama-server and model that come with DeepDive. Started when first needed, kept for the next request, asleep
//! (its memory given back) after a while without any, and gone when DeepDive is, however DeepDive ends.

use crate::{http::Auth, keys::Secret, service::{picks, Service}, Warm};
use deepdive_types::{config::{Kind, Provider}, Choice, Message, Model, ModelError, Skills};
use std::{
    net::{TcpListener, TcpStream},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG},
        System::{JobObjects::*, Threading::CREATE_NO_WINDOW},
    },
};

const USUAL_MODEL: &str = "Qwen3.5-0.8B-Q8_0.gguf";
/// Seconds without a request before the model leaves memory. `DEEPDIVE_MODEL_IDLE` overrides it; -1 is never.
const IDLE: i64 = 600;

/// The folder that holds `runtime\llama-server.exe` and `models`: the program's own or one just above it.
fn folder() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    // Cargo keeps test programs further down.
    let up = if cfg!(test) { 9 } else { 5 };
    // Never the root of a drive: any account on the computer may create folders there.
    let found = exe.ancestors().skip(1).take(up).filter(|d| d.parent().is_some()).find(|d| d.join("runtime\\llama-server.exe").is_file() && d.join("models").is_dir());
    found.map(Path::to_path_buf)
}

/// `wanted` is a file name in `models`, a full path, or empty for the usual one.
fn model_file(folder: &Path, wanted: &str) -> Option<PathBuf> {
    let models = folder.join("models");
    let first = models.join(if wanted.is_empty() { USUAL_MODEL } else { wanted });
    if first.is_file() || !wanted.is_empty() {
        return first.is_file().then_some(first);
    }
    let mut others: Vec<PathBuf> = std::fs::read_dir(models).ok()?.filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gguf"))).collect();
    others.sort();
    others.into_iter().next()
}

struct Running {
    child: Child,
    job: HANDLE,
    service: Arc<Service>,
}
// The job handle is only ever closed.
unsafe impl Send for Running {}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        unsafe {
            let _ = CloseHandle(self.job);
        }
    }
}

/// Shared by every `Bundled` with the same model, so reloading the settings never loads it twice.
pub struct Server {
    exe: PathBuf,
    model: PathBuf,
    running: Mutex<Option<Running>>,
}

/// A job that ends everything in it when its last handle closes, which Windows does even if DeepDive crashes.
fn job(child: &Child) -> windows::core::Result<HANDLE> {
    unsafe {
        let job = CreateJobObjectW(None, PCWSTR::null())?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = std::mem::size_of_val(&limits) as u32;
        let set = SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits as *const _ as *const _, size)
            .and_then(|_| AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())));
        set.map(|_| job).inspect_err(|_| {
            let _ = CloseHandle(job);
        })
    }
}

/// Room for what one request may hold, and how many are answered at once. A whole task needs a full page in one request.
fn room(model: &str) -> [&'static str; 2] {
    if picks(model) { ["16384", "2"] } else { ["8192", "4"] }
}

#[cfg(test)]
#[test]
fn a_model_that_plans_has_room_for_a_page() {
    let each = |m: &str| room(m).map(|n| n.parse::<u32>().unwrap()).into_iter().reduce(|all, slots| all / slots).unwrap();
    assert!(each("Qwen3.5-2B-Q4_K_M.gguf") >= 8192);
    assert_eq!(room("Qwen3.5-0.8B-Q8_0.gguf"), ["8192", "4"], "the small one stays as light as it is");
}

impl Server {
    fn start(&self, layers: &str) -> Result<Running, ModelError> {
        let failed = |why: String| ModelError::NotRunning(format!("the model that comes with DeepDive could not be started: {why}"));
        let port = TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| failed(e.to_string()))?.port();
        // Without a key, any web page open in a browser could send this server requests.
        let mut random = [0u8; 24];
        if unsafe { BCryptGenRandom(None, &mut random, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.is_err() {
            return Err(failed("Windows gave no random numbers".into()));
        }
        let key: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let idle = std::env::var("DEEPDIVE_MODEL_IDLE").ok().and_then(|s| s.parse().ok()).unwrap_or(IDLE);
        let mut command = Command::new(&self.exe);
        // The person's own llama.cpp settings must not change where this one listens or make it log prompts.
        for (name, _) in std::env::vars_os().filter(|(n, _)| n.to_string_lossy().to_uppercase().starts_with("LLAMA_")) {
            command.env_remove(name);
        }
        let [context, slots] = room(&self.name());
        let mut child = command
            .arg("-m").arg(&self.model)
            .args(["--host", "127.0.0.1", "--port", &port.to_string(), "-ngl", layers, "-c", context, "-np", slots])
            // Prompts already seen may stay in memory, but not up to the usual 8 GB of them.
            .args(["--cache-ram", "64", "--offline", "--no-ui", "--no-slots", "--sleep-idle-seconds", &idle.to_string()])
            .env("LLAMA_API_KEY", &key)
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn()
            .map_err(|e| failed(e.to_string()))?;
        let job = match job(&child) {
            Ok(job) => job,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(failed(format!("error {:#x}", e.code().0)));
            }
        };
        let auth = Auth::Once(Arc::new(Secret::new(key)));
        let about = Provider { kind: Kind::Bundled, url: String::new(), model: self.name(), key: String::new() };
        // From here on, leaving early drops this and so ends the server.
        let service = Service::with(Kind::Bundled, "DeepDive's own model", &format!("http://127.0.0.1:{port}"), auth, &about);
        let mut running = Running { child, job, service: Arc::new(service?) };
        let until = Instant::now() + Duration::from_secs(120);
        while Instant::now() < until {
            // Quick while nobody listens yet, patient once somebody does: a busy computer may need longer to answer.
            let there = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(100)).is_ok();
            let up = there && running.service.client.get("/health").limit(Duration::from_secs(2)).send().is_ok_and(|a| a.ok());
            // Checked after the answer: if something else took the port, ours has ended.
            if let Ok(Some(_)) = running.child.try_wait() {
                return Err(failed("it ended while starting, perhaps for lack of memory".into()));
            }
            if up {
                return Ok(running);
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        Err(failed("it took more than two minutes".into()))
    }

    pub fn ready(&self) -> Result<Arc<Service>, ModelError> {
        let mut running = self.running.lock().unwrap();
        if let Some(r) = running.as_mut() {
            if let Ok(None) = r.child.try_wait() {
                return Ok(r.service.clone());
            }
            *running = None;
        }
        // Without enough graphics memory it ends at once; the processor alone is slower but works.
        let started = self.start("99").or_else(|_| self.start("0"))?;
        Ok(running.insert(started).service.clone())
    }

    /// Ends a server that no longer answers, unless another thread has already replaced it.
    fn give_up(&self, failed: &Arc<Service>) {
        let mut running = self.running.lock().unwrap();
        if running.as_ref().is_some_and(|r| Arc::ptr_eq(&r.service, failed)) {
            *running = None;
        }
    }

    fn name(&self) -> String {
        self.model.file_name().unwrap_or_default().to_string_lossy().into()
    }
}

pub struct Bundled(pub Arc<Server>);

impl Bundled {
    pub fn new(p: &Provider) -> Result<Self, ModelError> {
        static SERVERS: Mutex<Vec<Weak<Server>>> = Mutex::new(Vec::new());
        let missing = |what: String| ModelError::NotRunning(format!("{what} is missing; see README.md for where to get it"));
        let folder = folder().ok_or_else(|| missing("runtime\\llama-server.exe or the models folder".into()))?;
        let wanted = p.model.trim();
        let model = model_file(&folder, wanted).ok_or_else(|| missing(format!("models\\{}", if wanted.is_empty() { USUAL_MODEL } else { wanted })))?;
        let mut servers = SERVERS.lock().unwrap();
        servers.retain(|s| s.strong_count() > 0);
        if let Some(same) = servers.iter().filter_map(Weak::upgrade).find(|s| s.model == model) {
            return Ok(Self(same));
        }
        let server = Arc::new(Server { exe: folder.join("runtime\\llama-server.exe"), model, running: Mutex::new(None) });
        servers.push(Arc::downgrade(&server));
        Ok(Self(server))
    }

    #[doc(hidden)]
    pub fn process(&self) -> Option<u32> {
        self.0.running.lock().unwrap().as_ref().map(|r| r.child.id())
    }
}

impl Warm for Bundled {
    fn warm(&self) {
        if let Ok(s) = self.0.ready() {
            s.warm();
        }
    }
}

impl Model for Bundled {
    fn label(&self) -> String {
        format!("DeepDive's own model: {}", self.0.name())
    }

    fn skills(&self) -> Skills {
        Skills { plans: picks(&self.0.name()), local: true, sees: false }
    }

    fn choose(&self, request: &str, window: &str, options: &[String]) -> Result<Choice, ModelError> {
        let service = self.0.ready()?;
        match service.choose(request, window, options) {
            // It crashed or was closed from outside: start it again, once.
            Err(ModelError::NotRunning(_)) => {
                self.0.give_up(&service);
                self.0.ready()?.choose(request, window, options)
            }
            other => other,
        }
    }

    fn chat(&self, messages: &[Message], max_tokens: u32, piece: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError> {
        self.0.ready()?.chat(messages, max_tokens, piece)
    }

    fn guided(&self) -> bool {
        true
    }

    fn chat_as(&self, messages: &[Message], max_tokens: u32, shape: &serde_json::Value, piece: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError> {
        self.0.ready()?.chat_as(messages, max_tokens, shape, piece)
    }
}
