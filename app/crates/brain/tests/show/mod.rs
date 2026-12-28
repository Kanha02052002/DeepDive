//! Tests that show themselves: the requests are typed into DeepDive's own bar, on the real screen. The keyboard stays with the
//! person, and what is behind the bar is made up.
#![allow(dead_code)]

use deepdive_types::{config::Config, *};
use std::sync::atomic::Ordering;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The real bar on the real screen, with the made-up computer behind it: the person sees each request being typed and answered.
pub struct Show {
    pub bar: deepdive_ui::Poster,
    /// The job that Enter goes to, and the tag it is known by.
    pub to: Arc<Mutex<Option<(deepdive_brain::Handle, String)>>>,
    pub over: Arc<std::sync::atomic::AtomicBool>,
}
impl Show {
    pub fn new() -> Self {
        let mut config = Config { mode: Mode::Live, ..Config::default() };
        // Away from the DeepDive that is installed.
        config.look.place = "left".into();
        (config.look.follow_screen, config.look.companion) = (false, false);
        let to: Arc<Mutex<Option<(deepdive_brain::Handle, String)>>> = Arc::default();
        let over = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = channel();
        let (target, end) = (to.clone(), over.clone());
        std::thread::spawn(move || {
            let send = Arc::new(move |c: Command| {
                if let Some((handle, t)) = target.lock().unwrap().as_ref() {
                    // The window in front is the person's; only the made-up ones may be used.
                    handle.send(match c {
                        Command::Run { request, mode, background, from, .. } => Command::Run { request, mode, window: None, background, from, tag: t.clone() },
                        c => c,
                    });
                }
            });
            let ui = deepdive_ui::Ui::new(&config, send).hands_off();
            let _ = tx.send(ui.poster());
            ui.run();
            end.store(true, Ordering::SeqCst);
        });
        let bar = rx.recv().expect("the bar");
        while !bar.ready() && !over.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(20));
        }
        Self { bar, to, over }
    }

    pub fn ask(&self, request: &str) {
        let letters: Vec<char> = request.chars().collect();
        for n in 1..=letters.len() {
            self.bar.type_in(&letters[..n].iter().collect::<String>());
            std::thread::sleep(Duration::from_millis(28));
        }
        std::thread::sleep(Duration::from_millis(350));
        self.bar.enter();
    }
}
