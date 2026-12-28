#![windows_subsystem = "windows"]

use deepdive::{ago, in_words, Engine};
use deepdive_models as models;
use deepdive_types::{config::Config, Command, Event};
use deepdive_ui::{Checked, Found, Offer, Past, Services, Ui};
use std::sync::{Arc, OnceLock};
use windows::{
    core::{w, HSTRING},
    Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION},
};

fn tell(text: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("DeepDive"), MB_ICONINFORMATION) };
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("voice-helper") {
        std::process::exit(deepdive_voice::helper());
    }
    // A mistake in the settings is said, and never written over.
    let (config, mistake) = match Config::load() {
        Ok(c) => (c, None),
        Err(e) => (Config::default(), Some(e.to_string())),
    };
    deepdive::diary::begin("DeepDive", &config);
    let engine = Arc::new(OnceLock::<Engine>::new());
    let to_engine = engine.clone();
    let ui = Ui::new(&config, Arc::new(move |c: Command| {
        if let Some(e) = to_engine.get() {
            e.send(c);
        }
    }))
    .services(Services {
        save_key: Box::new(|name, key| models::keys::save(name, key).map_err(|e| e.to_string())),
        delete_key: Box::new(|name| models::keys::delete(name).map_err(|e| e.to_string())),
        has_key: Box::new(models::keys::exists),
        found: Box::new(|()| models::found().into_iter().map(|f| Found { kind: f.kind, url: f.url, models: f.models }).collect()),
        check: Box::new(|config, name| {
            let c = models::check(name, config);
            Checked { writes: c.writes, picks: c.picks }
        }),
        offered: Box::new(|config, name| {
            models::offered(name, config).map(|all| all.into_iter().map(|o| Offer { id: o.id, free: o.free, writes: o.writes }).collect())
        }),
        history: Box::new(|n| {
            deepdive_brain::history(n).iter().map(|r| Past { when: ago(r.at), request: in_words(r), result: r.result.clone() }).collect()
        }),
        has_kitten: Box::new(|()| deepdive_voice::has_kitten()),
        languages: Box::new(|()| deepdive_voice::languages()),
        can_wake: deepdive_voice::can_wake(),
        name_advice: Box::new(deepdive_voice::name_advice),
        suggest: Box::new(deepdive::suggest::suggest),
        ..Default::default()
    });
    let poster = ui.poster();
    // Keys saved by earlier versions move into the encrypted file now, not when they are first used.
    let keys: Vec<String> = config.models.providers.values().map(|q| q.key.clone()).filter(|k| !k.is_empty()).collect();
    if !keys.is_empty() {
        std::thread::spawn(move || for k in keys { models::keys::exists(&k); });
    }
    let started = Engine::start(config, move |e| poster.post(e));
    let doors = match started.open_doors() {
        Ok(d) => d,
        Err(_) => {
            started.close();
            return tell("DeepDive is already open. Look for it at the top of the screen, or for its icon near the clock.");
        }
    };
    let _ = engine.set(started.clone());
    if let Some(e) = mistake {
        ui.poster().post(Event::Note { job: 0, text: format!("The settings file has a mistake, so the usual settings are in use: {e}"), problem: true });
    }
    ui.run();
    drop(doors);
    started.close();
    deepdive_types::trace::log("app", "closed");
}
