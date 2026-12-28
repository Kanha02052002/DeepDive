//! Made-up states for the tests and the examples.

use crate::story::*;
use crate::pick::{Hit, HitKind};
use deepdive_types::{Event, Mode, State, Window};

/// Every state, made from the same events the worker sends.
pub fn states() -> Vec<(&'static str, Story)> {
    let win = || Some(Window { id: 1, title: "Untitled - Notepad".into(), app: "Notepad".into(), pid: 1, owner: 0 });
    let new = |mode| {
        let mut m = Story::new(mode, "ctrl+shift+space");
        m.apply(Event::Following { window: win() }, 0);
        m
    };
    let run = |mode, of, number, step: &str| {
        let mut m = new(mode);
        m.act(Act::Run("Save this as plan and close it".into()), 0);
        m.apply(Event::Started { job: 1, request: "Save this as plan and close it".into(), background: false, tag: String::new() }, 0);
        if !step.is_empty() {
            for n in 1..number {
                m.apply(Event::Step { job: 1, number: n, of, text: format!("Press \"Next\" on page {n}") }, 0);
            }
            m.apply(Event::Step { job: 1, number, of, text: step.into() }, 0);
        }
        m
    };
    let mut all = Vec::new();
    all.push(("rest", new(Mode::Preview)));
    all.push(("rest live", new(Mode::Live)));
    let mut m = new(Mode::Preview);
    m.act(Act::Talk(true), 0);
    all.push(("listening", m));
    let mut m = new(Mode::Preview);
    m.act(Act::Speak, 0);
    all.push(("listening freely", m));
    let hear = |m: &mut Story, words: &[&str]| words.iter().for_each(|w| drop(m.apply(Event::Hearing { text: w.to_string() }, 0)));
    let mut m = new(Mode::Preview);
    m.act(Act::Speak, 0);
    hear(&mut m, &["open the no", "open the notepad and"]);
    all.push(("listening with words", m));
    let mut m = new(Mode::Preview);
    m.act(Act::Speak, 0);
    let long = "open the notepad and write a letter to everyone in the house about the meeting on Friday, and do not forget to say that the door will be locked from six in the evening because of the";
    hear(&mut m, &[long, &format!("{long} rain")]);
    all.push(("listening to a lot", m));
    let mut m = new(Mode::Preview);
    m.act(Act::Talk(true), 0);
    hear(&mut m, &["open the notepad and type red shoes"]);
    m.act(Act::Talk(false), 0);
    all.push(("listening is over", m));
    let mut m = new(Mode::Preview);
    m.act(Act::Talk(true), 0);
    m.act(Act::Talk(false), 0);
    all.push(("listening is over without words", m));
    let mut m = new(Mode::Preview);
    m.act(Act::Open, 0);
    all.push(("typing", m));
    let mut m = new(Mode::Preview);
    m.act(Act::Open, 0);
    m.act(Act::Menu, 0);
    all.push(("typing with the menu", m));
    let mut m = new(Mode::Live);
    m.act(Act::Open, 0);
    m.act(Act::Behind, 0);
    all.push(("typing live", m));
    let file = |name: &str, place: &str, open| Hit { kind: HitKind::File, name: name.into(), place: place.into(), path: format!("C:\\{name}"), open };
    let mut m = new(Mode::Live);
    m.act(Act::Open, 0);
    m.type_in("wwe");
    m.found("wwe", vec![file("WWE list.pdf", "Documents", true), file("WWE 2K25.torrent", "Downloads", false)], 0);
    all.push(("typing a name", m));
    let mut m = new(Mode::Preview);
    m.apply(Event::Heard { text: "press safe and close the window with the very long name that nobody can remember".into(), confidence: 0.4 }, 0);
    m.type_in("press safe and close the window with the very long name that nobody can remember");
    m.found(&m.typed.clone(), vec![], 0);
    all.push(("typing unsure", m));
    let mut m = new(Mode::Preview);
    m.act(Act::Run("x".into()), 0);
    all.push(("thinking", m));
    let mut m = run(Mode::Live, 3, 2, "Type plan in \"File name\"");
    m.apply(Event::Ahead { job: 1, steps: vec!["press Save".into()] }, 0);
    m.apply(Event::Chose { job: 1, what: "File name".into(), sure: Some(0.94) }, 0);
    all.push(("working", m));
    let mut m = run(Mode::Live, 1, 1, "Press Save");
    m.apply(Event::Chose { job: 1, what: "Save".into(), sure: None }, 0);
    all.push(("working once", m));
    let mut m = run(Mode::Live, 1, 1, "Press Save");
    m.apply(Event::Note { job: 1, text: "Opened \"WWE list.pdf\"".into(), problem: false }, 0);
    m.apply(Event::Finished { job: 1, ok: true, can_undo: 0 }, 0);
    all.push(("done", m));
    let mut m = run(Mode::Live, 12, 6, "Press \"Next\" and wait for the page with the list of invoices from this month to finish loading");
    m.apply(Event::State { state: State::Waiting }, 0);
    m.act(Act::Mode(Mode::Guide), 0);
    all.push(("working long", m));
    let mut m = run(Mode::Live, 3, 3, "Press Delete");
    m.apply(Event::Ask { job: 1, ask: 9, question: "Press \"Don't save\" in Notepad?".into(), reason: "What you typed since the last save would be lost. This cannot be undone.".into() }, 0);
    all.push(("asking", m));
    let mut m = new(Mode::Live);
    m.apply(Event::Started { job: 1, request: "Clear the list".into(), background: false, tag: "mcp-1".into() }, 0);
    m.apply(Event::Ask { job: 1, ask: 9, question: "Press \"Clear all\" in Notepad?".into(), reason: "This may delete something.".into() }, 0);
    all.push(("asking for another app", m));
    let mut m = run(Mode::Live, 3, 3, "Press Delete");
    let q = format!("Send \"{}\" to everyone on the list?", "Quarterly figures and the notes from the last meeting ".repeat(4));
    m.apply(Event::Ask { job: 1, ask: 9, question: q, reason: "I am only 52% sure this is the button you mean. ".repeat(9) }, 0);
    all.push(("asking long", m));
    let mut m = run(Mode::Live, 3, 3, "");
    m.apply(Event::Note { job: 1, text: "Saved as plan and closed".into(), problem: false }, 0);
    m.apply(Event::Finished { job: 1, ok: true, can_undo: 2 }, 0);
    all.push(("result", m));
    let mut m = run(Mode::Preview, 3, 3, "");
    m.apply(Event::Note { job: 1, text: "would press \"Save\"".into(), problem: false }, 0);
    m.apply(Event::Finished { job: 1, ok: true, can_undo: 0 }, 0);
    all.push(("result preview", m));
    let mut m = run(Mode::Live, 3, 3, "");
    m.apply(Event::Note { job: 1, text: "Notepad is still loading, so nothing was pressed".into(), problem: true }, 0);
    m.apply(Event::Finished { job: 1, ok: false, can_undo: 0 }, 0);
    all.push(("problem", m));
    let mut m = run(Mode::Guide, 2, 2, "");
    m.apply(Event::Finished { job: 1, ok: true, can_undo: 0 }, 0);
    all.push(("result guide", m));
    let mut m = new(Mode::Preview);
    m.apply(Event::Heard { text: String::new(), confidence: 0.0 }, 0);
    all.push(("problem hearing", m));
    let mut m = run(Mode::Preview, 1, 1, "");
    m.apply(Event::Reply { job: 1, text: "The window shows three invoices. Two are paid. The third, from Norrland Paper, is due on Friday and comes to 4,180 kr.".into(), last: false }, 0);
    all.push(("reply", m));
    let mut m = run(Mode::Preview, 1, 1, "");
    m.apply(Event::Reply { job: 1, text: "Here is what changed since the last time, with the newest first and one line for each. ".repeat(24), last: true }, 0);
    m.apply(Event::Finished { job: 1, ok: true, can_undo: 0 }, 0);
    all.push(("reply long", m));
    for (long, typed) in [(1, ""), (1, "open the"), (24, "open the")] {
        let mut m = run(Mode::Preview, 1, 1, "");
        m.apply(Event::Reply { job: 1, text: "Movies holds 12 films and 3 folders. The newest one is from Friday. ".repeat(long), last: true }, 0);
        m.apply(Event::Finished { job: 1, ok: true, can_undo: 0 }, 0);
        m.act(Act::Open, 0);
        m.type_in(typed);
        all.push((if typed.is_empty() { "typing after a reply" } else if long == 1 { "typing more after a reply" } else { "typing after a long reply" }, m));
    }
    let mut m = run(Mode::Live, 1, 1, "");
    m.apply(Event::Reply { job: 1, text: "Which one do you mean: \"Studio One\" or \"Studio Two\"?".into(), last: true }, 0);
    m.apply(Event::Finished { job: 1, ok: true, can_undo: 0 }, 0);
    all.push(("asks back", m));
    let mut m = new(Mode::Preview);
    m.act(Act::Run("How much disk space is left".into()), 0);
    m.apply(Event::Started { job: 1, request: "How much disk space is left".into(), background: false, tag: String::new() }, 0);
    m.apply(Event::Reply { job: 1, text: "Disk C: has 27 GB free of 237 GB. Disk D: has 512 GB free of 954 GB.".into(), last: true }, 0);
    m.apply(Event::Finished { job: 1, ok: true, can_undo: 0 }, 0);
    all.push(("disks", m));
    let mut m = new(Mode::Preview);
    for (i, r) in ["Rename the photos from the trip", "Tell me when the download has finished"].iter().enumerate() {
        m.apply(Event::Started { job: 5 + i as u32, request: r.to_string(), background: true, tag: String::new() }, 0);
    }
    m.apply(Event::Step { job: 5, number: 4, of: 9, text: "Type \"Lofoten 04\" in \"Name\"".into() }, 0);
    all.push(("rest with two in the background", m));
    let mut m = new(Mode::Live);
    m.apply(Event::Started { job: 5, request: "Rename the photos from the trip".into(), background: true, tag: String::new() }, 0);
    m.apply(Event::Step { job: 5, number: 6, of: 9, text: "Type \"Lofoten 04\" in \"Name\"".into() }, 0);
    m.act(Act::Run("Press Save".into()), 0);
    m.apply(Event::Started { job: 6, request: "Press Save".into(), background: false, tag: String::new() }, 0);
    m.apply(Event::Step { job: 6, number: 1, of: 2, text: "Press \"Save\"".into() }, 0);
    all.push(("working beside one in the background", m));
    let mut m = new(Mode::Preview);
    for (i, r) in ["Rename the photos from the trip", "Tell me when the download has finished"].iter().enumerate() {
        m.apply(Event::Started { job: 5 + i as u32, request: r.to_string(), background: true, tag: String::new() }, 0);
    }
    m.apply(Event::Step { job: 5, number: 4, of: 9, text: "Type \"Lofoten 04\" in \"Name\"".into() }, 0);
    m.act(Act::Jobs, 0);
    all.push(("background list", m));
    all
}

