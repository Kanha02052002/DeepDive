//! The real bundled model, so all of this is ignored by default. Needs `runtime` and `models` two folders up.
//! Run with: cargo test --release -p deepdive-models eval -- --ignored --nocapture --test-threads=1
//!
//! `eval.jsonl` holds the 67 requests of `tests\eval_model.py` with the options in the order the Python version showed
//! them, and what the model answered then.

use crate::{ask, open, server::Bundled, service::Service, warm, Warm};
use deepdive_types::{
    config::{Config, Kind, Provider},
    Choice, Message, Model, ModelError,
};
use serde_json::Value;
use std::{
    process::Command,
    time::{Duration, Instant},
};

fn bundled() -> Bundled {
    Bundled::new(&Provider { kind: Kind::Bundled, url: String::new(), model: String::new(), key: String::new() }).unwrap()
}

fn cases() -> Vec<Value> {
    include_str!("eval.jsonl").lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn options(case: &Value, roles: bool) -> Vec<String> {
    let all = case["options"].as_array().into_iter().flatten().map(|o| o.as_str().unwrap());
    all.map(|o| if roles { o.into() } else { o.split_once(" \"").unwrap().1.trim_end_matches('"').into() }).collect()
}

fn median(mut ms: Vec<f64>) -> f64 {
    ms.sort_by(f64::total_cmp);
    ms[ms.len() / 2]
}

struct Score {
    right: usize,
    sure: usize,
    sure_right: usize,
}

#[allow(clippy::type_complexity)]
fn score(what: &str, part: &str, roles: bool, choose: &dyn Fn(&str, &str, &[String]) -> Result<Choice, ModelError>) -> Score {
    let mut s = Score { right: 0, sure: 0, sure_right: 0 };
    let (mut ms, mut n) = (Vec::new(), 0);
    for case in cases().iter().filter(|c| c["set"] == part) {
        n += 1;
        let options = options(case, roles);
        let t = Instant::now();
        let pick = choose(case["request"].as_str().unwrap(), case["screen"].as_str().unwrap(), &options).unwrap();
        if !options.is_empty() {
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let got = pick.index.map(|i| ask::names(&options)[i].name.clone());
        let right = got.as_deref() == case["want"].as_str();
        let sure = pick.confidence as f64 >= 0.7;
        s.right += right as usize;
        s.sure += sure as usize;
        s.sure_right += (right && sure) as usize;
    }
    let slowest = ms.iter().copied().fold(0.0, f64::max);
    println!("{what}, {part}: {}/{n} right; {}/{} when at least 70% sure; median {:.0} ms, slowest {slowest:.0} ms", s.right, s.sure_right, s.sure, median(ms));
    s
}

#[test]
#[ignore = "needs the real model"]
fn eval_same_as_python() {
    let b = bundled();
    let t = Instant::now();
    let service = b.0.ready().unwrap();
    println!("started in {:?}", t.elapsed());
    // Question by question first: same text, same answer, same probability.
    let (mut worst, mut calls, mut other) = (0f64, 0, 0);
    for case in cases() {
        let named = ask::names(&options(&case, true));
        let (title, request) = (ask::title(case["screen"].as_str().unwrap()), case["request"].as_str().unwrap());
        for call in case["calls"].as_array().into_iter().flatten() {
            let question = call["question"].as_str().unwrap();
            let p = if let Some(was) = call["fits"].as_f64() {
                let pick = named.iter().find(|n| question.contains(&format!("\nControl: {} \"{}\"\n", n.role, n.name))).unwrap();
                assert_eq!(ask::fit_question(&title, request, pick), question);
                (service.fits(&title, request, pick).unwrap(), was)
            } else {
                let mut names: Vec<&str> = named.iter().map(|n| n.name.as_str()).collect();
                if ask::question(&title, request, &[&names[..], &[ask::NONE]].concat()) != question {
                    names.reverse();
                }
                names.push(ask::NONE);
                assert_eq!(ask::question(&title, request, &names), question);
                let (name, p) = service.pick(&title, request, &names).unwrap();
                if name != call["answer"].as_str().unwrap() {
                    other += 1;
                    println!("answered {name:?} ({p:.3}) instead of {} ({})", call["answer"], call["p"]);
                    continue;
                }
                (p, call["p"].as_f64().unwrap())
            };
            calls += 1;
            worst = worst.max((p.0 - p.1).abs());
        }
    }
    println!("{calls} answers the same as Python's, {other} different; largest difference in probability {worst:.4}");
    let all = |roles| {
        let what = if roles { "with roles" } else { "names only" };
        ["first", "new"].map(|part| score(what, part, roles, &|r, w, o| b.choose(r, w, o)))
    };
    let [first, new] = all(true);
    all(false);
    assert!(first.right >= 28 && first.sure_right + 2 >= first.sure, "worse than Python on the first 37");
    assert!(new.right >= 22 && new.sure_right + 3 >= new.sure, "worse than Python on the newer 30");
}

/// How the other services are asked, tried on the same model: how much is a stated confidence worth?
#[test]
#[ignore = "needs the real model"]
fn eval_stated_confidence() {
    let b = bundled();
    let service = b.0.ready().unwrap();
    let once = |s: &Service, r: &str, w: &str, o: &[String]| match o.is_empty() {
        true => s.choose(r, w, o),
        false => s.choose_stated(r, &ask::title(w), &ask::names(o)),
    };
    for part in ["first", "new"] {
        score("stated, asked once", part, true, &|r, w, o| once(&service, r, w, o));
        score("stated, must agree when reversed", part, true, &|r, w, o| {
            let one = once(&service, r, w, o)?;
            let back: Vec<String> = o.iter().rev().cloned().collect();
            let two = once(&service, r, w, &back)?;
            let same = one.index == two.index.map(|i| o.len() - 1 - i);
            Ok(Choice { confidence: if same { one.confidence.min(two.confidence) } else { 0.0 }, ..one })
        });
    }
}

fn alive(pid: u32) -> bool {
    let out = Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH"]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).contains("llama-server")
}
fn graphics_memory() -> String {
    let out = Command::new("nvidia-smi").args(["--query-gpu=memory.used", "--format=csv,noheader"]).output();
    out.map_or("unknown".into(), |o| String::from_utf8_lossy(&o.stdout).trim().into())
}

#[test]
#[ignore = "needs the real model"]
fn eval_life_of_the_server() {
    std::env::set_var("DEEPDIVE_MODEL_IDLE", "4");
    let before = graphics_memory();
    let config = Config::default();
    let model = open("local", &config).unwrap();
    assert!(model.skills().local && !model.skills().plans, "the 0.8B model does not plan");
    let handle = bundled();
    assert_eq!(handle.process(), None, "nothing is started until it is needed");
    let options = ["button \"Bold\"".to_string(), "button \"Undo\"".to_string()];

    let t = Instant::now();
    warm(&*model);
    println!("warm returned after {:?}", t.elapsed());
    let choice = model.choose("reverse my last change", "Notes", &options).unwrap();
    println!("first choice {:?} after {:?}", choice, t.elapsed());
    let pid = handle.process().unwrap();
    let t = Instant::now();
    model.choose("make the text thicker", "Notes", &options).unwrap();
    println!("second choice took {:?}; graphics memory {before} before, {} now", t.elapsed(), graphics_memory());

    // The settings are read again: the old model is closed only after the new one is open.
    let second = open("local", &config).unwrap();
    second.choose("make the text thicker", "Notes", &options).unwrap();
    assert_eq!(handle.process(), Some(pid), "one server for both");
    drop(second);

    println!("our own memory, the server not counted: {:.1} MB private working set", crate::tests::memory());

    let mut asked = 0;
    let said = model.chat(&[Message { role: "user".into(), content: "Say hello.".into(), ..Message::default() }], 40, &mut |p| {
        asked += !p.is_empty() as u32;
        true
    });
    println!("chat: {said:?} in {asked} pieces");
    let stopped = model.chat(&[Message { role: "user".into(), content: "Count to one hundred.".into(), ..Message::default() }], 400, &mut |p| p.is_empty());
    assert_eq!(stopped, Err(ModelError::Stopped));

    std::thread::sleep(Duration::from_secs(8));
    println!("asleep: graphics memory {}", graphics_memory());
    assert!(alive(pid));
    let t = Instant::now();
    model.choose("make the text thicker", "Notes", &options).unwrap();
    println!("choice that woke it took {:?}", t.elapsed());

    // Our own server, closed from outside.
    assert!(Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).output().unwrap().status.success());
    let t = Instant::now();
    model.choose("make the text thicker", "Notes", &options).unwrap();
    println!("choice after a crash took {:?}", t.elapsed());
    let pid = handle.process().unwrap();
    drop((model, handle));
    assert!(!alive(pid), "gone when nobody has it open");
}

/// Ends this very test program without any clean-up, as a crash would. Started by the test below.
#[test]
#[ignore = "only a helper for the next test"]
fn helper_that_crashes() {
    if std::env::var_os("DEEPDIVE_TEST_CRASH").is_some() {
        let b = bundled();
        b.warm();
        println!("server:{}:", b.process().unwrap());
        std::process::abort();
    }
}

#[test]
#[ignore = "needs the real model"]
fn eval_server_ends_when_we_crash() {
    let out = Command::new(std::env::current_exe().unwrap()).args(["helper_that_crashes", "--ignored", "--nocapture"]).env("DEEPDIVE_TEST_CRASH", "1").output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let pid: u32 = text.split("server:").nth(1).unwrap().split(':').next().unwrap().parse().unwrap();
    assert!(!out.status.success());
    std::thread::sleep(Duration::from_millis(500));
    assert!(!alive(pid), "server {pid} outlived us");
}
