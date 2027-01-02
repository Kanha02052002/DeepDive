//! DeepDive's face: the island near the screen's top edge, the companion that points at things, the icon near the clock and
//! the settings window.
//!
//! ```no_run
//! # use std::sync::Arc;
//! let config = deepdive_types::config::Config::load().unwrap();
//! let ui = deepdive_ui::Ui::new(&config, Arc::new(|command| println!("{command:?}")));
//! let poster = ui.poster(); // give this to the worker; it may be used from any thread
//! ui.run(); // on the main thread, until the person quits
//! ```
//!
//! The island itself turns `Event::Heard` into `Command::Run` (or into text to be checked when the words are unsure), because it
//! is what knows the mode and the window in use. Whoever produces `Heard` must not also run it.

mod access;
#[doc(hidden)]
pub mod companion;
#[doc(hidden)]
pub mod demo;
mod cursor;
mod edit;
#[doc(hidden)]
pub mod icons;
#[doc(hidden)]
pub mod logo;
#[doc(hidden)]
pub mod mark;
#[doc(hidden)]
pub mod paint;
#[doc(hidden)]
pub mod pick;
#[doc(hidden)]
pub mod scene;
#[doc(hidden)]
pub mod settings;
mod shell;
#[doc(hidden)]
pub mod spring;
#[doc(hidden)]
pub mod stage;
#[doc(hidden)]
pub mod story;
#[doc(hidden)]
pub mod text;
#[doc(hidden)]
pub mod theme;
#[doc(hidden)]
pub mod tray;
mod win;

pub use pick::{Hit, HitKind};
pub use shell::OWN_INPUT;
#[doc(hidden)]
pub use shell::{FRAMES, FRAME_US};

use deepdive_types::{config::{Config, Kind}, Command, Event};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_COMMAND};

/// A model server that answers on this computer.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub kind: Kind,
    pub url: String,
    pub models: Vec<String>,
}

/// A model that a service offers.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub id: String,
    pub free: bool,
    pub writes: bool,
}

/// What a trial showed: how many milliseconds each kind of work took, or why it failed.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    pub writes: Result<u32, String>,
    pub picks: Result<u32, String>,
}

/// One line of the history page.
#[derive(Clone, Debug, PartialEq)]
pub struct Past {
    /// For example "Today, 14:05".
    pub when: String,
    pub request: String,
    /// What came of it, in plain words.
    pub result: String,
}

type Call<A, R> = Box<dyn Fn(A) -> R + Send + Sync>;
type SaveKey = Box<dyn Fn(&str, &str) -> Result<(), String> + Send + Sync>;
/// Tells apps and files for what is typed. Called as `(typed, still wanted, found so far)`.
pub type Suggest = dyn Fn(&str, &(dyn Fn() -> bool + Sync), &mut dyn FnMut(Vec<Hit>)) + Send + Sync;
/// Asks something about one model of these settings, which may not be saved yet.
type OnModel<R> = Box<dyn Fn(&Config, &str) -> R + Send + Sync>;
type OnKey<R> = Box<dyn Fn(&str) -> R + Send + Sync>;

/// What the settings window needs from the other parts. Everything left out is shown as not available.
pub struct Services {
    /// Stores a key under a name. The text is overwritten as soon as this returns, so it must not be kept.
    pub save_key: SaveKey,
    pub delete_key: OnKey<Result<(), String>>,
    pub has_key: OnKey<bool>,
    /// Looks for model servers on this computer. Runs on a thread of its own, so it may take a moment.
    pub found: Call<(), Vec<Found>>,
    /// Tries a model. Runs on a thread of its own.
    pub check: OnModel<Checked>,
    /// The models that a service offers. Runs on a thread of its own.
    pub offered: OnModel<Result<Vec<Offer>, String>>,
    /// What is wrong with a name to be called by, if anything.
    pub name_advice: OnKey<Option<&'static str>>,
    /// Whether it can be called by its name. Without this the setting is not shown.
    pub can_wake: bool,
    /// The latest requests, newest first, at most this many.
    pub history: Call<usize, Vec<Past>>,
    /// Whether the KittenTTS voices are on this computer.
    pub has_kitten: Call<(), bool>,
    /// The languages that can be listened for: "en-US" and "English (United States)".
    pub languages: Call<(), Vec<(String, String)>>,
    /// Apps and files whose names fit what is being typed. Runs on a thread of its own and has to end soon after it is no
    /// longer wanted.
    pub suggest: Box<Suggest>,
}

impl Default for Services {
    fn default() -> Self {
        let off = || Err("Keys cannot be stored in this version".to_string());
        Self {
            save_key: Box::new(move |_, _| off()),
            delete_key: Box::new(move |_| off()),
            has_key: Box::new(|_| false),
            found: Box::new(|_| Vec::new()),
            check: Box::new(|_, _| Checked { writes: Err("This version cannot test models".into()), picks: Err("This version cannot test models".into()) }),
            offered: Box::new(|_, _| Ok(Vec::new())),
            name_advice: Box::new(|_| None),
            can_wake: false,
            history: Box::new(|_| Vec::new()),
            has_kitten: Box::new(|_| false),
            languages: Box::new(|_| Vec::new()),
            suggest: Box::new(|_, _, _| {}),
        }
    }
}

#[derive(Default)]
struct Shared {
    queue: Mutex<VecDeque<Event>>,
    window: AtomicIsize,
    /// What a test has typed so far.
    typed: Mutex<String>,
}

/// Sends news to the interface from any thread, without waiting.
#[derive(Clone)]
pub struct Poster(Arc<Shared>);

impl Poster {
    pub fn post(&self, e: Event) {
        let mut q = self.0.queue.lock().unwrap();
        let first = q.is_empty();
        match (q.back_mut(), &e) {
            // Only the latest loudness matters.
            (Some(last @ Event::Loudness { .. }), Event::Loudness { .. }) => *last = e,
            _ => q.push_back(e),
        }
        drop(q);
        if first {
            self.wake(shell::WM_WAKE, 0);
        }
    }

    fn wake(&self, message: u32, what: usize) {
        let w = self.0.window.load(Ordering::SeqCst);
        if w != 0 {
            unsafe {
                let _ = PostMessageW(HWND(w as _), message, WPARAM(what), LPARAM(0));
            }
        }
    }

    /// Closes the interface, as choosing Quit does.
    pub fn quit(&self) {
        self.wake(WM_COMMAND, 7);
    }

    /// For tests that show themselves: puts these words into the box, without taking the keyboard.
    #[doc(hidden)]
    pub fn type_in(&self, words: &str) {
        *self.0.typed.lock().unwrap() = words.into();
        self.wake(shell::WM_TYPE, 0);
    }

    #[doc(hidden)]
    pub fn enter(&self) {
        self.wake(shell::WM_TYPE, 1);
    }

    #[doc(hidden)]
    pub fn ready(&self) -> bool {
        self.0.window.load(Ordering::SeqCst) != 0
    }

    #[doc(hidden)]
    pub fn menu(&self, what: usize) {
        self.wake(WM_COMMAND, what);
    }
}

pub struct Ui {
    config: Config,
    send: Arc<dyn Fn(Command) + Send + Sync>,
    services: Services,
    shared: Arc<Shared>,
}

impl Ui {
    /// `send` is called on the interface's thread and has to return at once.
    pub fn new(config: &Config, send: Arc<dyn Fn(Command) + Send + Sync>) -> Self {
        unsafe {
            // Does nothing when the program's manifest has already said so.
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        Self { config: config.clone(), send, services: Services::default(), shared: Arc::default() }
    }

    /// Leaves the keyboard and the shortcut alone, for tests that show themselves.
    #[doc(hidden)]
    pub fn hands_off(self) -> Self {
        shell::HANDS_OFF.store(true, Ordering::SeqCst);
        self
    }

    pub fn services(mut self, s: Services) -> Self {
        self.services = s;
        self
    }

    pub fn poster(&self) -> Poster {
        Poster(self.shared.clone())
    }

    /// Shows the interface and returns when the person quits. Has to be called on the main thread.
    pub fn run(self) {
        unsafe {
            let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        if let Err(e) = shell::run(self.config, self.send, Arc::new(self.services), self.shared) {
            eprintln!("DeepDive could not show its window: {e}");
        }
    }
}
