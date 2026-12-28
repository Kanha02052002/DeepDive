//! `deepdive`: the same engine from a terminal. Uses the running app when there is one.

use deepdive::{ago, in_words, look, open_model, windows, Engine};
use deepdive_links::{hub, mcp};
use deepdive_models as models;
use deepdive_types::{config::{self, Config}, Command, Event, From, Mode, Window};
use std::{
    io::{self, BufRead, IsTerminal, Write},
    process::exit,
    sync::mpsc::channel,
    time::Duration,
};

const HELP: &str = "\
Drives Windows apps from plain instructions.

  deepdive \"click Save then press tab\"     shows what it would do; changes nothing
    --live                                 really does it
    --guide                                points at the control and leaves it to you
    --background                           works without your mouse, keyboard or front window
    --window \"part of a title\"             the window to work in (otherwise the last one you used)
    --yes-to-nothing                       never waits for an answer: risky steps are refused

  deepdive windows                         open windows
  deepdive look \"part of a title\"          the controls DeepDive can see there (--json for scripts)
  deepdive undo [how many]                 puts back the latest changes, when the app is running
  deepdive stop                            stops everything the running app is doing
  deepdive history [how many]              latest steps, with timings
  deepdive models                          model servers found here, and what is in use
  deepdive key save NAME | delete NAME     keys for cloud models, kept encrypted, for this Windows account only
  deepdive doctor                          checks that everything needed is in place
  deepdive mcp [--live]                    lets other AI agents use DeepDive
  deepdive settings                        where the settings file is
";

fn fail(why: impl std::fmt::Display) -> ! {
    eprintln!("{why}");
    exit(1)
}

fn find(windows: Vec<Window>, part: &str) -> Window {
    let part_low = part.to_lowercase();
    let mut hits: Vec<Window> = windows.into_iter().filter(|w| w.title.to_lowercase().contains(&part_low)).collect();
    match hits.len() {
        1 => hits.remove(0),
        0 => fail(format!("No open window has \"{part}\" in its title.")),
        n => fail(format!("{n} windows have \"{part}\" in their title. Use more of it.")),
    }
}

/// Prints one event; true or false when the job is over.
fn show(e: &Event, answer: &mut dyn FnMut(u64, bool), ask: bool) -> Option<bool> {
    match e {
        Event::Step { number, of, text, .. } => println!("[{number}/{of}] {text}"),
        Event::Chose { what, sure, .. } => match sure {
            Some(s) => println!("  chose {what} ({:.0}% sure)", s * 100.0),
            None => println!("  chose {what}"),
        },
        Event::Note { text, problem, .. } => println!("  {}{text}", if *problem { "! " } else { "" }),
        Event::Reply { text, last, .. } => {
            print!("{text}{}", if *last { "\n" } else { "" });
            let _ = io::stdout().flush();
        }
        Event::Ask { ask: id, question, reason, .. } => {
            let yes = ask && {
                print!("  {question} ({reason}) [y/N] ");
                let _ = io::stdout().flush();
                let mut line = String::new();
                io::stdin().lock().read_line(&mut line).is_ok() && matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
            };
            if !ask {
                println!("  {question} ({reason}): not done, because nobody can answer here");
            }
            answer(*id, yes);
        }
        Event::Finished { ok, .. } => {
            println!("{}", if *ok { "Finished." } else { "Not finished." });
            return Some(*ok);
        }
        _ => {}
    }
    None
}

fn run(args: &[String]) -> i32 {
    let (mut mode, mut background, mut window, mut request, mut ask) = (Mode::Preview, false, None, String::new(), io::stdin().is_terminal());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--live" => mode = Mode::Live,
            "--guide" => mode = Mode::Guide,
            "--background" => background = true,
            "--yes-to-nothing" => ask = false,
            "--window" => window = Some(it.next().cloned().unwrap_or_else(|| fail("--window needs part of a title"))),
            a if a.starts_with("--") => fail(format!("Unknown option {a}. Run deepdive --help.")),
            a => request = format!("{request} {a}").trim().into(),
        }
    }
    if request.is_empty() {
        fail("Say what to do, for example: deepdive \"click Save\"");
    }
    let window = window.map(|part| find(windows().unwrap_or_else(|e| fail(e)), &part));
    if let Some(w) = &window {
        println!("Window: {}", w.title);
    }
    let command = Command::Run { request, mode, window: window.map(|w| w.id), background, from: From::Person, tag: "command line".into() };
    if let Some(client) = hub::connect_person() {
        let outcome = client.run(&command, &mut |e| {
            show(e, &mut |ask, yes| drop(client.send(&Command::Answer { ask, yes })), ask);
        });
        return match outcome {
            hub::Outcome::Done => 0,
            hub::Outcome::NotDone => 1,
            hub::Outcome::Unknown(why) | hub::Outcome::Refused(why) => fail(why),
        };
    }
    let (tx, rx) = channel();
    let config = Config::load().unwrap_or_else(|e| fail(format!("The settings file has a mistake: {e}")));
    deepdive::diary::begin("the command line", &config);
    let engine = Engine::start(config, move |e| drop(tx.send(e)));
    engine.send(command);
    let mut mine = None;
    let code = loop {
        let Ok(e) = rx.recv_timeout(Duration::from_secs(3600)) else { break 1 };
        if let Event::Started { job, tag, .. } = &e {
            // The first is the request; a second one is a "tell me when" it left running, and is waited for as well.
            if tag == "command line" {
                mine = Some(*job);
            }
        }
        if let Event::Finished { job, .. } = &e {
            if Some(*job) != mine {
                continue;
            }
        }
        if let Some(ok) = show(&e, &mut |ask, yes| engine.send(Command::Answer { ask, yes }), ask) {
            break !ok as i32;
        }
    };
    engine.close();
    code
}

fn doctor() -> i32 {
    let mut bad = 0;
    let mut line = |ok: bool, what: &str, detail: String| {
        println!("  {}  {what}: {detail}", if ok { "ok     " } else { "PROBLEM" });
        bad += !ok as i32;
    };
    let config = match Config::load() {
        Ok(c) => {
            line(true, "settings", config::home().join("config.toml").display().to_string());
            c
        }
        Err(e) => {
            line(false, "settings", e.to_string());
            Config::default()
        }
    };
    match windows() {
        Ok(w) => line(!w.is_empty(), "reading the screen", format!("{} windows open", w.len())),
        Err(e) => line(false, "reading the screen", e),
    }
    let options = ["button \"Bold\"".to_string(), "button \"Save\"".to_string()];
    match open_model(&config.models.choose, &config) {
        // A made-up question, so nothing from the screen is sent anywhere.
        Ok(m) => match m.choose("make the text thicker", "Test", &options) {
            Ok(_) => line(true, "model", m.label()),
            Err(e) => line(false, "model", format!("{}: {e}", m.label())),
        },
        Err(e) => line(false, "model", e.to_string()),
    }
    line(true, "app", if hub::connect().is_some() { "running" } else { "not running" }.into());
    bad.min(1)
}

fn key(args: &[String]) -> i32 {
    let (Some(what), Some(name)) = (args.first(), args.get(1)) else { fail("Use: deepdive key save NAME, or deepdive key delete NAME") };
    let done = match what.as_str() {
        "save" => {
            let mut secret = hidden("Key (it will not be shown): ");
            let done = models::keys::save(name, secret.trim());
            // Overwritten rather than left behind in memory.
            unsafe { secret.as_bytes_mut() }.fill(0);
            done
        }
        "delete" => models::keys::delete(name),
        _ => fail("Use: deepdive key save NAME, or deepdive key delete NAME"),
    };
    match done {
        Ok(()) => {
            println!("Done.");
            0
        }
        Err(e) => fail(e),
    }
}

fn hidden(prompt: &str) -> String {
    use windows::Win32::System::Console::*;
    eprint!("{prompt}");
    let mut line = String::new();
    unsafe {
        let (input, mut mode) = (GetStdHandle(STD_INPUT_HANDLE).unwrap_or_default(), CONSOLE_MODE(0));
        let console = GetConsoleMode(input, &mut mode).is_ok();
        if console {
            let _ = SetConsoleMode(input, mode & !ENABLE_ECHO_INPUT);
        }
        let _ = io::stdin().lock().read_line(&mut line);
        if console {
            let _ = SetConsoleMode(input, mode);
        }
    }
    eprintln!();
    line
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or_default();
    let count = |usual| rest.iter().find_map(|a| a.parse().ok()).unwrap_or(usual);
    exit(match args.first().map(String::as_str) {
        None | Some("--help" | "-h" | "help") => {
            print!("{HELP}");
            0
        }
        Some("voice-helper") => deepdive_voice::helper(),
        Some("mcp") => mcp::serve(rest.iter().any(|a| a == "--live")),
        Some("windows") => {
            windows().unwrap_or_else(|e| fail(e)).iter().for_each(|w| println!("{:<24} {}", w.app, w.title));
            0
        }
        Some("look") => {
            let part = rest.iter().find(|a| !a.starts_with("--")).unwrap_or_else(|| fail("Say which window: deepdive look \"part of a title\""));
            let rules = Config::load().unwrap_or_else(|e| fail(e)).apps;
            let s = look(find(windows().unwrap_or_else(|e| fail(e)), part).id, &rules).unwrap_or_else(|e| fail(e));
            if rest.iter().any(|a| a == "--json") {
                println!("{}", serde_json::to_string_pretty(&s).unwrap_or_default());
            } else {
                for e in s.elements.iter().filter(|e| !e.name.is_empty()) {
                    println!("{:<10} {}{}", format!("{:?}", e.role).to_lowercase(), e.name, if e.enabled { "" } else { "  (off)" });
                }
                println!("{} controls in {} ms", s.elements.len(), s.took_ms);
            }
            0
        }
        Some("undo") | Some("stop") => {
            let c = hub::connect_person().unwrap_or_else(|| fail("DeepDive is not running, so there is nothing to do that to."));
            let undo = args[0] == "undo";
            c.send(&if undo { Command::Undo { count: count(1) } } else { Command::Stop { job: None } }).unwrap_or_else(|e| fail(e));
            while undo {
                match c.next(Duration::from_secs(15)) {
                    Ok(Some(e)) => {
                        if let Some(ok) = show(&e, &mut |ask, yes| drop(c.send(&Command::Answer { ask, yes })), io::stdin().is_terminal()) {
                            exit(!ok as i32);
                        }
                    }
                    Ok(None) => fail("DeepDive did not answer in time."),
                    Err(e) => fail(e),
                }
            }
            0
        }
        Some("history") => {
            for r in deepdive_brain::history(count(20) as usize) {
                println!("{:<12} {:<10} {}   look {} ms, choose {} ms, act {} ms", ago(r.at), r.result, in_words(&r), r.look_ms, r.choose_ms, r.act_ms);
            }
            0
        }
        Some("models") => {
            let c = Config::load().unwrap_or_else(|e| fail(e));
            let or_off = |s: &str| if s.is_empty() { "off".to_string() } else { s.to_string() };
            println!("Picks controls: {}\nPlans and answers: {}\nSteps in when one fails: {}", c.models.choose, or_off(&c.models.plan), or_off(&c.models.fallback));
            let found = models::found();
            if found.is_empty() {
                println!("No other model server is running on this computer.");
            }
            found.iter().for_each(|f| println!("Found {:?} at {}: {}", f.kind, f.url, f.models.join(", ")));
            0
        }
        Some("key") => key(rest),
        Some("doctor") => doctor(),
        Some("settings") => {
            println!("{}", config::home().join("config.toml").display());
            0
        }
        Some(_) => run(&args),
    });
}
