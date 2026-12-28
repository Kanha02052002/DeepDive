//! A short run on the real computer that shows itself: requests are typed into the bar and really carried out, in windows that
//! this run opened and in no others. Notepad brings back the person's own tabs, so the line goes into a new tab, and only after
//! that tab was seen to be empty.

use deepdive::Engine;
use deepdive_screen::WindowsScreen;
use deepdive_types::{config::Config, Command, Element, Event, Mode, Role, Screen, Window, WindowId};
use deepdive_ui::{Poster, Ui};
use std::{
    sync::{atomic::{AtomicBool, Ordering::SeqCst}, mpsc::{channel, Receiver, RecvTimeoutError}, Arc, OnceLock},
    thread::sleep,
    time::{Duration, Instant},
};

const LINE: &str = "DeepDive typed this line by itself";

struct Run {
    bar: Poster,
    engine: Engine,
    events: Receiver<Event>,
    screen: WindowsScreen,
    over: Arc<AtomicBool>,
    /// What this run opened: how to close it, its program and its window.
    opened: Vec<(&'static str, &'static str, WindowId)>,
    /// The line is in Notepad and not yet taken out again.
    typed: bool,
}

fn ms(n: u64) {
    sleep(Duration::from_millis(n));
}

impl Run {
    /// Types a request into the bar and waits for its end. A question is answered with yes only when `yes` allows it.
    fn ask(&mut self, request: &str, yes: bool) -> Result<(), String> {
        if self.over.load(SeqCst) {
            return Err("the bar was closed".into());
        }
        while self.events.try_recv().is_ok() {}
        let letters: Vec<char> = request.chars().collect();
        for n in 1..=letters.len() {
            self.bar.type_in(&letters[..n].iter().collect::<String>());
            ms(35);
        }
        ms(400);
        self.bar.enter();
        let (end, mut job, mut said) = (Instant::now() + Duration::from_secs(40), None, vec![]);
        loop {
            match self.events.recv_timeout(Duration::from_millis(200)) {
                Ok(Event::Started { job: j, .. }) => job = Some(j),
                Ok(Event::Note { text, .. } | Event::Reply { text, .. }) => said.push(text),
                Ok(Event::Ask { ask, question, reason, .. }) => {
                    println!("    asks: {question} ({reason}) -> {}", if yes { "yes" } else { "no" });
                    ms(1300);
                    self.engine.send(Command::Answer { ask, yes });
                }
                Ok(Event::Finished { job: j, ok, .. }) if Some(j) == job => {
                    println!("{} {request:44} {}", if ok { "done  " } else { "FAILED" }, said.join(" / "));
                    ms(900);
                    return if ok { Ok(()) } else { Err(format!("\"{request}\" did not work: {}", said.join(" / "))) };
                }
                Err(RecvTimeoutError::Disconnected) => return Err("the engine ended".into()),
                _ if Instant::now() > end => return Err(format!("\"{request}\" did not end in time")),
                _ => {}
            }
        }
    }

    fn of(&mut self, app: &str) -> Vec<Window> {
        self.screen.windows().into_iter().filter(|w| w.app.eq_ignore_ascii_case(app)).collect()
    }

    fn open(&mut self, request: &str, app: &'static str, close: &'static str) -> Result<WindowId, String> {
        self.ask(request, false)?;
        for _ in 0..40 {
            if let [w] = &self.of(app)[..] {
                let id = w.id;
                self.opened.push((close, app, id));
                return Ok(id);
            }
            ms(150);
        }
        Err(format!("{app} did not show one window"))
    }

    /// The tabs of Notepad and its text area. Only whether there is text is looked at, never the text.
    fn notepad(&mut self, id: WindowId) -> Result<(usize, String, Element), String> {
        let title = self.of("Notepad").into_iter().find(|w| w.id == id).ok_or("Notepad is gone")?.title;
        let all = self.screen.snapshot(id).map_err(|e| e.to_string())?.elements;
        let tabs = all.iter().filter(|e| e.role == Role::Tab).count();
        let mut text: Vec<Element> = all.into_iter().filter(|e| e.role == Role::Document || e.role == Role::Field).collect();
        if text.len() != 1 {
            return Err(format!("expected one text area, there are {}", text.len()));
        }
        Ok((tabs, title, text.remove(0)))
    }

    fn close(&mut self, request: &str, app: &str, id: WindowId) -> Result<(), String> {
        if self.of(app).iter().map(|w| w.id).ne([id]) {
            return Err(format!("{app} has another window now, so nothing is closed"));
        }
        self.ask(request, true)?;
        for _ in 0..40 {
            if self.of(app).is_empty() {
                return Ok(());
            }
            ms(150);
        }
        Err(format!("{app} is still open"))
    }

    fn all(&mut self) -> Result<(), String> {
        for app in ["Notepad", "CalculatorApp", "mspaint"] {
            if !self.of(app).is_empty() {
                return Err(format!("{app} is already open, so this does not start"));
            }
        }
        let note = self.open("open notepad", "Notepad", "close notepad")?;
        ms(1200);
        let (before, ..) = self.notepad(note)?;
        self.ask("press ctrl+n", true)?;
        let new = |(tabs, title, text): &(usize, String, Element)| *tabs == before + 1 && title.trim_start_matches('*').starts_with("Untitled") && !text.filled;
        let mine = self.notepad(note)?;
        println!("    a new, empty tab: {} (tabs {} -> {})", new(&mine), before, mine.0);
        if !new(&mine) {
            return Err("the new tab could not be told for certain, so nothing was typed".into());
        }
        self.typed = true;
        self.ask(&format!("type {LINE}"), false)?;
        let typed = self.notepad(note)?;
        println!("    the line is in the new tab: {}", typed.2.filled && typed.0 == before + 1);
        let calc = self.open("open calculator", "CalculatorApp", "close calculator")?;
        let paint = self.open("open paint", "mspaint", "close paint")?;
        ms(1500);
        self.close("close paint", "mspaint", paint)?;
        self.close("close calculator", "CalculatorApp", calc)?;
        self.ask("switch to notepad", false)?;
        self.ask("press ctrl+z", true)?;
        self.tidy(note, before)
    }

    /// Takes the line out again and closes the new tab, which has to be the one in front, and then Notepad.
    fn tidy(&mut self, note: WindowId, before: usize) -> Result<(), String> {
        let new = |(tabs, title, text): &(usize, String, Element)| *tabs == before + 1 && title.trim_start_matches('*').starts_with("Untitled") && !text.filled;
        let mut now = self.notepad(note)?;
        if now.2.filled && now.0 == before + 1 && now.1.trim_start_matches('*').starts_with(&LINE[..8]) {
            self.ask("press ctrl+a", false)?;
            self.ask("press backspace", true)?;
            now = self.notepad(note)?;
        }
        if !new(&now) {
            return Err(format!("the new tab is not empty again, so Notepad stays open ({} tabs, text: {})", now.0, now.2.filled));
        }
        self.typed = false;
        self.ask("press ctrl+w", true)?;
        if self.of("Notepad").is_empty() {
            return Ok(());
        }
        println!("    tabs again as before: {}", self.notepad(note).is_ok_and(|n| n.0 == before));
        self.close("close notepad", "Notepad", note)
    }
}

fn main() {
    // Never the person's own settings, models or logs.
    let home = std::env::var("DEEPDIVE_HOME").expect("DEEPDIVE_HOME has to be a folder for tests");
    println!("settings and logs of this run: {home}");
    let mut config = Config { mode: Mode::Live, ..Config::default() };
    config.apps.only = ["Notepad", "Calculator", "CalculatorApp", "Paint", "mspaint"].map(String::from).to_vec();
    (config.models.choose, config.models.plan, config.models.fallback) = ("none".into(), String::new(), String::new());
    config.models.providers.clear();
    config.look.place = "left".into();
    deepdive::diary::begin("DeepDive real run", &config);
    let engine = Arc::new(OnceLock::<Engine>::new());
    let to = engine.clone();
    let ui = Ui::new(&config, Arc::new(move |c: Command| if let Some(e) = to.get() { e.send(c) })).hands_off();
    let (bar, (tx, events)) = (ui.poster(), channel());
    let (post, tx) = (bar.clone(), std::sync::Mutex::new(tx));
    let started = Engine::start(config, move |e| {
        let _ = tx.lock().unwrap().send(e.clone());
        post.post(e);
    });
    let _ = engine.set(started.clone());
    let over = Arc::new(AtomicBool::new(false));
    let (end, last) = (over.clone(), started.clone());
    let worker = std::thread::spawn(move || {
        while !bar.ready() {
            ms(20);
        }
        ms(1500);
        let mut run = Run { bar: bar.clone(), engine: started, events, screen: WindowsScreen::new().expect("the screen"), over, opened: vec![], typed: false };
        // "finish 6": Notepad was left open with the new tab in front of the six others.
        let left = std::env::args().skip_while(|a| a != "finish").nth(1).and_then(|n| n.parse().ok());
        let done = match (left, &run.of("Notepad")[..]) {
            (Some(before), [w]) => run.tidy(w.id, before),
            (Some(_), _) => Err("there is not exactly one Notepad window".into()),
            (None, _) => run.all(),
        };
        match done {
            Ok(()) => println!("\nFINISHED: everything worked and the windows are closed"),
            Err(why) => {
                println!("\nSTOPPED: {why}");
                // Closing Notepad keeps every tab, so it may be closed unless the line is still in it.
                for (request, app, id) in std::mem::take(&mut run.opened) {
                    if run.of(app).iter().any(|w| w.id == id) && !(app == "Notepad" && run.typed) {
                        println!("{:?}", run.close(request, app, id));
                    }
                }
            }
        }
        ms(1500);
        bar.quit();
    });
    ui.run();
    end.store(true, SeqCst);
    let _ = worker.join();
    last.close();
}
