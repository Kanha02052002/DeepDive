//! Plays the sample of a voice on the real speakers and prints what the voice reports: `aloud moods`.
use deepdive_types::{config, Event, State};
use std::{sync::mpsc::channel, time::{Duration, Instant}};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("voice-helper") {
        std::process::exit(deepdive_voice::helper());
    }
    let speaker = std::env::args().nth(1).unwrap_or_else(|| "moods".into());
    let (tx, rx) = channel();
    let voice = deepdive_voice::Voice::new(&config::Voice { speaker, ..Default::default() }, false, 0, move |e| drop(tx.send(e)));
    let start = Instant::now();
    voice.sample();
    while let Ok(e) = rx.recv_timeout(Duration::from_secs(20)) {
        println!("{:5} ms {e:?}", start.elapsed().as_millis());
        if e == (Event::State { state: State::Ready }) { break; }
    }
}
