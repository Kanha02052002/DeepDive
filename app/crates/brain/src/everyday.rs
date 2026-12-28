//! Things people ask of the whole computer or of a window itself: sound, music, minimising, closing, a screenshot.

use crate::steps::{unquote, Kind, Step};
use crate::words::{lead, tail};
use deepdive_types::{Frame, System};

fn is(s: &str, options: &[&str]) -> bool {
    options.iter().any(|o| s.eq_ignore_ascii_case(o))
}

fn system(raw: &str, shown: &str, what: &[(System, u32)]) -> Option<Step> {
    Some(Step { target: shown.into(), system: what.to_vec(), ..Step::new(Kind::System, raw) })
}

fn volume(s: &str, raw: &str) -> Option<Step> {
    use System::*;
    const NAMES: &[&str] = &["the volume", "volume", "the sound", "sound", "my volume"];
    const BIT: &[&str] = &["a little bit", "a little", "a bit", "slightly", "just a bit"];
    let (s, much) = match lead(s, BIT).map(|(_, r)| r).or_else(|| tail(s, BIT).map(|(r, _)| r)) {
        Some(rest) => (rest, 2),
        None => (s, 5),
    };
    if let Some((_, rest)) = lead(s, &["set", "change", "turn", "put"]).and_then(|(_, r)| lead(r, NAMES)).or_else(|| lead(s, NAMES)) {
        // "Volume down by 20"
        if let Some((way, n)) = lead(rest, &["up by", "down by", "up", "down"]).and_then(|(w, r)| Some((w, crate::steps::number(r.trim_end_matches(['%', ' ']).trim_end_matches(" percent"))?))).filter(|(_, n)| (1..=100).contains(n)) {
            return if way.to_lowercase().starts_with("up") { system(raw, "turn the volume up", &[(VolumeUp, n)]) } else { system(raw, "turn the volume down", &[(VolumeDown, n)]) };
        }
        let rest = lead(rest, &["up to", "down to", "to", "too", "at"]).map_or(rest, |(_, r)| r);
        let number = tail(rest.trim_end_matches(['%', ' ']), &["percent"]).map_or(rest.trim_end_matches(['%', ' ']), |(r, _)| r);
        let named = if is(number, &["half", "halfway", "the middle"]) { Some(50) } else if is(number, &["full", "max", "maximum", "the maximum"]) { Some(100) } else { None };
        if let Some(n) = named.or_else(|| crate::steps::number(number)) {
            let n = n.min(100);
            return system(raw, &format!("set the volume to {n}%"), &[(SetVolume, n)]);
        }
        if is(rest, &["up", "higher", "louder"]) {
            return system(raw, "turn the volume up", &[(VolumeUp, much)]);
        }
        if is(rest, &["down", "lower", "quieter"]) {
            return system(raw, "turn the volume down", &[(VolumeDown, much)]);
        }
        if is(rest, &["off"]) {
            return system(raw, "turn the sound off", &[(Mute, 1)]);
        }
        if is(rest, &["on"]) {
            return system(raw, "turn the sound on", &[(Unmute, 1)]);
        }
    }
    let after = |verbs: &[&'static str]| lead(s, verbs).is_some_and(|(_, r)| is(r, NAMES));
    if after(&["turn up", "increase", "raise"]) || is(s, &["louder", "make it louder", "turn it up"]) {
        return system(raw, "turn the volume up", &[(VolumeUp, much)]);
    }
    if after(&["turn down", "decrease", "reduce", "lower"]) || is(s, &["quieter", "make it quieter", "turn it down"]) {
        return system(raw, "turn the volume down", &[(VolumeDown, much)]);
    }
    if after(&["mute", "turn off"]) || is(s, &["mute the computer", "mute my computer", "mute the pc"]) {
        return system(raw, "turn the sound off", &[(Mute, 1)]);
    }
    if after(&["unmute", "turn on"]) || is(s, &["unmute the computer", "unmute my computer", "unmute the pc"]) {
        return system(raw, "turn the sound on", &[(Unmute, 1)]);
    }
    None
}

fn music(s: &str, raw: &str) -> Option<Step> {
    use System::*;
    const NAMES: &[&str] = &["music", "the music", "my music", "song", "the song", "this song", "video", "the video", "track", "the track", "playback", "the playback"];
    let after = |verbs: &[&'static str]| lead(s, verbs).is_some_and(|(_, r)| is(r, NAMES));
    if after(&["play", "pause", "resume", "stop", "continue"]) {
        return system(raw, "press the play and pause key", &[(PlayPause, 1)]);
    }
    if after(&["next", "skip"]) || is(s, &["play the next song", "play next song", "go to the next song", "next one please"]) {
        return system(raw, "go to the next track", &[(Next, 1)]);
    }
    if after(&["previous", "last"]) || is(s, &["play the previous song", "play previous song", "go to the previous song", "go back a song"]) {
        return system(raw, "go to the previous track", &[(Previous, 1)]);
    }
    None
}

fn frame(s: &str, raw: &str) -> Option<Step> {
    let make = |how, name: &str| Some(Step { target: unquote(name).into(), frame: Some(how), ..Step::new(Kind::Frame, raw) });
    const HERE: &[&str] = &["this", "it", "window", "the window", "this window", "this app", "the app", "this program", "current window", "the current window"];
    if is(s, &["show desktop", "show the desktop", "show me the desktop", "go to the desktop", "go to desktop", "minimize everything", "minimise everything", "minimize all windows", "minimise all windows", "minimize all", "minimise all"]) {
        return system(raw, "show the desktop", &[(System::ShowDesktop, 1)]);
    }
    for (verbs, how) in [
        (&["minimize", "minimise"][..], Frame::Minimise),
        (&["maximize", "maximise"], Frame::Maximise),
        (&["restore"], Frame::Restore),
        (&["close", "quit", "exit"], Frame::Close),
    ] {
        let Some((verb, name)) = lead(s, verbs) else { continue };
        if is(name, HERE) || name.is_empty() && matches!(how, Frame::Minimise | Frame::Maximise) {
            return make(how, "");
        }
        if name.is_empty() || verb == "restore" {
            return None;
        }
        if how == Frame::Close && is(name, &["tab", "the tab", "this tab", "current tab", "the current tab"]) {
            return Some(Step { target: "ctrl+w".into(), keys: "ctrl+w".into(), browser: true, ..Step::new(Kind::Keys, raw) });
        }
        // "close the panel" is a button in the window; whether an open window has this name is settled when it runs.
        // "Window" may be part of the title, so both are tried when it runs.
        let name = lead(name, &["the", "my"]).map_or(name, |(_, r)| r);
        return make(how, name).map(|s| Step { other: unquote(tail(name, &["window", "app"]).map_or(name, |(r, _)| r)).into(), ..s });
    }
    None
}

pub fn parse(s: &str, raw: &str) -> Option<Step> {
    if is(s, &["take a screenshot", "take screenshot", "screenshot", "take a screen shot", "capture the screen", "snip the screen"]) {
        return Some(Step { target: "open the screenshot tool".into(), text: "ms-screenclip:".into(), ..Step::new(Kind::Web, raw) });
    }
    if is(s, &["lock the computer", "lock my computer", "lock the pc", "lock my pc", "lock computer", "lock the screen", "lock windows"]) {
        return system(raw, "lock the computer", &[(System::Lock, 1)]);
    }
    volume(s, raw).or_else(|| music(s, raw)).or_else(|| frame(s, raw))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steps::parse as whole;
    use System::*;

    #[test]
    fn sound_and_music() {
        for (said, want) in [
            ("turn up the volume", vec![(VolumeUp, 5)]), ("turn the volume down", vec![(VolumeDown, 5)]), ("volume up", vec![(VolumeUp, 5)]), ("make it louder", vec![(VolumeUp, 5)]),
            ("set the volume to 30%", vec![(SetVolume, 30)]), ("set volume to 0", vec![(SetVolume, 0)]), ("volume 50 percent", vec![(SetVolume, 50)]),
            ("mute the sound", vec![(Mute, 1)]), ("turn the sound off", vec![(Mute, 1)]), ("unmute my computer", vec![(Unmute, 1)]), ("pause the music", vec![(PlayPause, 1)]), ("please skip this song", vec![(Next, 1)]), ("show the desktop", vec![(ShowDesktop, 1)]), ("lock my computer", vec![(Lock, 1)]),
        ] {
            assert_eq!((whole(said).kind, whole(said).system), (Kind::System, want), "{said}");
        }
        // These may well be buttons in the window.
        for said in ["play", "mute", "next", "click Mute", "close", "restore defaults", "volume", "turn on Dark theme"] {
            assert_eq!(whole(said).kind, Kind::Press, "{said}");
        }
    }

    #[test]
    fn windows_themselves() {
        for (said, how, name) in [("minimize this window", Frame::Minimise, ""), ("maximise", Frame::Maximise, ""), ("close notepad", Frame::Close, "notepad"), ("close this window", Frame::Close, ""), ("restore the window", Frame::Restore, "")] {
            let s = whole(said);
            assert_eq!((s.kind, s.frame, s.target.as_str()), (Kind::Frame, Some(how), name), "{said}");
        }
        assert_eq!(whole("close the tab").keys, "ctrl+w");
    }
}
