//! What goes through the engine, written down by `trace`: every request, step and answer, and what the models were asked.

use deepdive_types::{
    trace::{log, on, request},
    Choice, Command, Event, Message, Model, ModelError, Skills,
};
use std::{sync::Arc, time::Instant};

pub fn begin(program: &str, c: &deepdive_types::config::Config) {
    deepdive_types::trace::start(c.detailed_logs, c.keep_logs_days);
    log("app", format!("{program} {} started, process {}", env!("CARGO_PKG_VERSION"), std::process::id()));
    settings(c);
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        log("crash", p);
        usual(p);
    }));
}

/// The settings that decide how things go. No keys, no lists of programs.
pub fn settings(c: &deepdive_types::config::Config) {
    let (m, v) = (&c.models, &c.voice);
    log("app", format!("settings: mode {:?}, models: choose {:?}, plan {:?}, fallback {:?}, cloud sees the screen: {}; voice {}, wake {}, sends by itself {}", c.mode, m.choose, m.plan, m.fallback, m.allow_cloud, v.language, v.wake, v.send));
}

pub fn command(c: &Command) {
    if !on() {
        return;
    }
    match c {
        Command::Run { request: r, mode, background, from, .. } => log("ask", format!("{:?} asks, {mode:?}{}: {}", from, if *background { ", in the background" } else { "" }, request(r))),
        Command::File { path, show, .. } => log("ask", format!("picked from the list: {} {path}", if *show { "show" } else { "open" })),
        Command::App { name, .. } => log("ask", format!("picked from the list: open {name}")),
        Command::Answer { ask, yes } => log("ask", format!("question {ask}: {}", if *yes { "go ahead" } else { "no" })),
        Command::Stop { job } => log("ask", format!("stop {}", job.map_or("everything".into(), |j| format!("job {j}")))),
        Command::Undo { count } => log("ask", format!("undo {count}")),
        Command::Listen { on } => log("ask", if *on { "listen" } else { "stop listening" }),
        Command::TryVoice => log("ask", "try the voice"),
        Command::TryName { name } => log("ask", if name.is_some() { "try the name" } else { "stop trying the name" }),
        Command::Reload => log("ask", "the settings changed"),
        Command::Quit => log("ask", "quit"),
    }
}

/// Words that could hold something to type go through `request`; loudness and places on the screen are left out.
pub fn event(e: &Event) {
    if !on() {
        return;
    }
    match e {
        Event::State { state } => log("state", format!("{state:?}")),
        Event::Following { window } => log("window", window.as_ref().map_or("none".into(), |w| w.app.clone())),
        Event::Heard { text, confidence } => log("heard", format!("sure {confidence:.2}: {}", request(text))),
        Event::Woken => log("heard", "its name"),
        Event::Started { job, request: r, background, tag } => {
            log("job", format!("{job} begins{}{}: {}", if *background { " in the background" } else { "" }, if tag.is_empty() { "" } else { ", for another program" }, request(r)));
        }
        Event::Step { job, number, of, text } => log("job", format!("{job} step {number} of {of}: {}", request(text))),
        Event::Chose { job, what, sure } => log("job", format!("{job} chose {}{}", request(what), sure.map_or(String::new(), |s| format!(", sure {s:.2}")))),
        Event::Note { job, text, problem } => log(if *problem { "problem" } else { "job" }, format!("{job} {}", request(text))),
        Event::Ask { job, ask, question, reason } => log("job", format!("{job} question {ask}: {} Why: {}", request(question), request(reason))),
        Event::Reply { job, text, .. } if !text.trim().is_empty() => log("answer", format!("{job} {}", request(text))),
        Event::Finished { job, ok, can_undo } => log("job", format!("{job} {}, {can_undo} can be undone", if *ok { "is done" } else { "did not work" })),
        Event::Point { job, rect: r, .. } => log("job", format!("{job} points at {}, {}, {} wide and {} high", r.x, r.y, r.w, r.h)),
        Event::Reply { .. } | Event::Ahead { .. } | Event::Loudness { .. } | Event::Hearing { .. } | Event::NameHeard { .. } => {}
    }
}

/// A model that writes down what it was asked and what it said. What it saw on the screen is only counted.
pub struct Logged(pub Arc<dyn Model>);

impl Model for Logged {
    fn label(&self) -> String {
        self.0.label()
    }
    fn skills(&self) -> Skills {
        self.0.skills()
    }
    fn choose(&self, words: &str, window: &str, options: &[String]) -> Result<Choice, ModelError> {
        let began = Instant::now();
        let out = self.0.choose(words, window, options);
        let said = match &out {
            Ok(c) => format!("{} (sure {:.2}{})", c.index.and_then(|i| options.get(i)).map_or("none of them", |s| s), c.confidence, if c.measured { "" } else { ", its own word" }),
            Err(e) => format!("failed: {e}"),
        };
        log("model", format!("{}: which of {} controls is \"{}\"? {said}. {} ms", self.label(), options.len(), request(words), began.elapsed().as_millis()));
        out
    }
    fn weigh(&self, question: &str, about: &str, options: &[String]) -> Result<Choice, ModelError> {
        let began = Instant::now();
        let out = self.0.weigh(question, about, options);
        if let Ok(c) = &out {
            let said = c.index.and_then(|i| options.get(i)).map_or("none of them", |s| s.split(':').next().unwrap_or(s));
            log("model", format!("{}: {question} \"{}\": {said} (sure {:.2}). {} ms", self.label(), request(about), c.confidence, began.elapsed().as_millis()));
        }
        out
    }
    fn chat(&self, messages: &[Message], most: u32, piece: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError> {
        self.followed(messages, piece, |piece| self.0.chat(messages, most, piece))
    }
    fn guided(&self) -> bool {
        self.0.guided()
    }
    fn chat_as(&self, messages: &[Message], most: u32, shape: &serde_json::Value, piece: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError> {
        self.followed(messages, piece, |piece| self.0.chat_as(messages, most, shape, piece))
    }
}

impl Logged {
    fn followed(&self, messages: &[Message], piece: &mut dyn FnMut(&str) -> bool, ask: impl FnOnce(&mut dyn FnMut(&str) -> bool) -> Result<String, ModelError>) -> Result<String, ModelError> {
        let began = Instant::now();
        let mut first = None;
        let out = ask(&mut |p| {
            first.get_or_insert_with(|| began.elapsed());
            piece(p)
        });
        let said = match &out {
            Ok(text) => format!("said {}", request(text)),
            Err(e) => format!("failed: {e}"),
        };
        let size: usize = messages.iter().map(|m| m.content.chars().count()).sum();
        log("model", format!("{}: {} messages, {size} letters; first word after {} ms, all after {} ms; {said}", self.label(), messages.len(), first.map_or(0, |f| f.as_millis()), began.elapsed().as_millis()));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Says(&'static str);
    impl Model for Says {
        fn label(&self) -> String {
            "Test".into()
        }
        fn skills(&self) -> Skills {
            Skills { plans: true, local: true, sees: false }
        }
        fn choose(&self, _: &str, _: &str, _: &[String]) -> Result<Choice, ModelError> {
            Ok(Choice { index: Some(1), confidence: 0.9, measured: true })
        }
        fn chat(&self, _: &[Message], _: u32, piece: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError> {
            piece(self.0);
            Ok(self.0.into())
        }
    }

    #[test]
    fn what_a_model_can_do_is_not_lost_on_the_way() {
        struct Guided;
        impl Model for Guided {
            fn label(&self) -> String {
                "Test".into()
            }
            fn skills(&self) -> Skills {
                Skills::default()
            }
            fn choose(&self, _: &str, _: &str, _: &[String]) -> Result<Choice, ModelError> {
                Err(ModelError::Stopped)
            }
            fn chat(&self, _: &[Message], _: u32, _: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError> {
                Ok("without a shape".into())
            }
            fn guided(&self) -> bool {
                true
            }
            fn chat_as(&self, _: &[Message], _: u32, shape: &serde_json::Value, _: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError> {
                Ok(shape.to_string())
            }
        }
        let m = Logged(Arc::new(Guided));
        assert!(m.guided());
        assert_eq!(m.chat_as(&[], 10, &serde_json::json!({"type": "object"}), &mut |_| true).unwrap(), r#"{"type":"object"}"#);
    }

    /// The only test in this program that turns the log on, in a folder of its own.
    #[test]
    fn a_whole_request_can_be_followed_and_no_secret_is_in_it() {
        let home = std::env::temp_dir().join(format!("deepdive-diary-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        std::env::set_var("DEEPDIVE_HOME", &home);
        begin("test", &Default::default());
        command(&Command::Run { request: "type hunter2 in the box".into(), mode: deepdive_types::Mode::Live, window: None, background: false, from: deepdive_types::From::Person, tag: String::new() });
        event(&Event::Started { job: 7, request: "type hunter2".into(), background: false, tag: String::new() });
        event(&Event::Note { job: 7, text: "Done: type \"hunter2\" in the box.".into(), problem: false });
        event(&Event::Loudness { level: 0.5 });
        let m = Logged(Arc::new(Says(r#"{"do":"type","text":"hunter2"}"#)));
        assert_eq!(m.choose("bold", "Private title", &["a".into(), "button \"Bold\"".into()]).unwrap().index, Some(1));
        m.chat(&[Message { role: "user".into(), content: "Private screen".into(), ..Message::default() }], 10, &mut |_| true).unwrap();
        event(&Event::Finished { job: 7, ok: true, can_undo: 1 });
        deepdive_types::trace::start(false, 14);
        let files: Vec<_> = std::fs::read_dir(home.join("logs")).unwrap().flatten().map(|f| f.path()).collect();
        let text: String = files.iter().map(|f| std::fs::read_to_string(f).unwrap()).collect();
        for w in ["test 0", "job     7 begins", "which of 2 controls is \"bold\"? button \"Bold\"", "1 messages, 14 letters", "7 is done"] {
            assert!(text.contains(w), "{w} is missing in {text}");
        }
        for w in ["hunter2", "Private"] {
            assert!(!text.contains(w), "{w} is in {text}");
        }
        std::fs::remove_dir_all(home).unwrap();
    }
}
