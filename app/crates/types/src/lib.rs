//! What the parts of DeepDive say to each other. Every module builds on this file and none of them owns it.

pub mod config;
pub mod trace;

use serde::{Deserialize, Serialize};
use std::fmt;

pub type WindowId = isize;

/// Everything `screen` sends as real input carries this as its extra information, and the island ignores such input,
/// so an action can never press DeepDive's own "Go ahead".
pub const OWN_INPUT: usize = 0x0DEE_9D1E;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn centre(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Button,
    Checkbox,
    Radio,
    Field,
    Document,
    Dropdown,
    ListItem,
    TreeItem,
    MenuItem,
    Tab,
    Link,
    Slider,
    Text,
    Other,
}

/// Which UI Automation patterns a control offers, so an action can avoid the real mouse and keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Can {
    pub press: bool,
    pub toggle: bool,
    pub select: bool,
    pub expand: bool,
    pub set_text: bool,
    pub scroll: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Element {
    /// Index within its snapshot. Only valid for the snapshot it came from.
    pub id: u32,
    pub role: Role,
    /// Visible name, with any shortcut hint such as "(Ctrl+B)" removed.
    pub name: String,
    pub automation_id: String,
    /// Tooltip or help text: an icon button may say "Delete" only here. Safety rules read it.
    pub help: String,
    /// Inside a dialog or message box.
    pub in_dialog: bool,
    /// Part of a web page, so its name was written by whoever made the page.
    pub web: bool,
    pub rect: Rect,
    pub enabled: bool,
    pub focused: bool,
    pub password: bool,
    /// The field or document already holds text. The text itself is never put here.
    pub filled: bool,
    pub on: Option<bool>,
    pub can: Can,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub id: WindowId,
    pub title: String,
    /// Program file name without ".exe".
    pub app: String,
    pub pid: u32,
    pub owner: WindowId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub window: Window,
    pub elements: Vec<Element>,
    pub took_ms: u32,
    /// Hash of names, roles, states and positions: equal values mean the screen looks settled.
    pub fingerprint: u64,
}

/// A control described well enough to find it again later, for undo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub window: WindowId,
    pub app: String,
    pub role: Role,
    pub name: String,
    pub automation_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Click {
    Left,
    Right,
    Double,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    /// Press, toggle, select or expand: whichever the control offers.
    Press { element: Element },
    Click { element: Element, click: Click },
    /// `append: false` replaces what the field holds. `element: None` types where the keyboard focus is.
    Type { element: Option<Element>, text: String, append: bool },
    /// For example "ctrl+shift+s".
    Keys { keys: String },
    /// Positive is down. `element: None` scrolls the window's main area.
    Scroll { element: Option<Element>, notches: i32 },
    Drag { from: Element, to: Element },
    /// A place in the window as the last picture of it showed it, in thousandths from the left and the top. Refused as stale
    /// when it looks different there by now.
    At { x: u32, y: u32, click: Click },
    /// Types where the cursor is, or presses keys, in a window that does not tell where that is. Only after the person said yes.
    Blind { text: String, keys: String },
    Activate { window: WindowId },
    Launch { app: String },
    /// Opens a website, a folder or a Windows settings page. Only what `safe_address` allows.
    /// `browser` is the one the person named, such as "chrome"; empty is the usual one.
    Go { to: String, browser: String },
    /// Shows a file or folder in File Explorer. Nothing is opened or run.
    Reveal { path: String },
    /// Opens a document, picture, song or video in its usual program. Only what `safe_file` allows.
    OpenFile { path: String },
    /// Opens a folder in File Explorer, so that what is in it can be seen. Only what `safe_folder` allows.
    OpenFolder { path: String },
    /// Something for the whole computer, such as the volume.
    System { what: System, times: u32 },
    /// Changes a window itself. Closing is only ever an ordinary close request.
    Frame { how: Frame },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum System {
    VolumeUp,
    VolumeDown,
    /// `times` is the volume wanted, in percent.
    SetVolume,
    Mute,
    Unmute,
    PlayPause,
    Next,
    Previous,
    ShowDesktop,
    Lock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Frame {
    Minimise,
    Maximise,
    Restore,
    Close,
}

/// Folders that may be opened by name.
const FOLDERS: &[&str] = &["Downloads", "Personal", "My Pictures", "My Music", "My Video", "Desktop", "RecycleBinFolder", "MyComputerFolder"];

/// May this be handed to Windows to open? Websites, Windows settings pages and a few known folders; never a file, a
/// program or any other kind of link, because those can run things.
pub fn safe_address(to: &str) -> bool {
    if to.len() > 4000 {
        return false;
    }
    if let Some(folder) = to.strip_prefix("shell:") {
        return FOLDERS.contains(&folder);
    }
    if let Some(page) = to.strip_prefix("ms-settings:") {
        return page.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
    }
    if to == "ms-screenclip:" {
        return true;
    }
    if !to.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\' | b'<' | b'>' | b'`' | b'^' | b'|')) {
        return false;
    }
    let lower = to.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://")) else { return false };
    // A name before an @ can pass for the site itself.
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    host.starts_with(|c: char| c.is_ascii_alphanumeric()) && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
}

/// Kinds of files that hold something to look at or listen to. Everything else could run something when opened.
const PLAIN_FILES: &[&str] = &[
    "txt", "md", "log", "csv", "json", "pdf", "rtf", "odt", "ods", "odp", "docx", "xlsx", "pptx", "epub", "jpg", "jpeg", "png", "gif", "bmp", "webp", "heic", "tif", "tiff", "mp3",
    "wav", "flac", "m4a", "ogg", "opus", "wma", "aac", "mp4", "mkv", "avi", "mov", "webm", "wmv", "m4v",
];

/// May this file be opened in its usual program? Decided by its ending, on a full path to a drive of this computer.
pub fn safe_file(path: &str) -> bool {
    let name = path.rsplit('\\').next().unwrap_or("");
    whole_path(path) && name.rsplit_once('.').is_some_and(|(_, e)| PLAIN_FILES.contains(&e.to_ascii_lowercase().as_str()))
}

/// A whole path on a drive, spelled plainly.
fn whole_path(path: &str) -> bool {
    let b = path.as_bytes();
    let whole = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\';
    // A second colon would name a hidden stream inside the file, and Windows drops dots and spaces at the end.
    whole && !path[2..].contains([':', '"', '/', '<', '>', '|', '?', '*']) && !path.chars().any(char::is_control) && !path.ends_with(['.', ' '])
}

/// May this be opened as a folder? Whether it is one has to be looked up as well. A name with ".{" can stand for a part of
/// Windows instead of a folder.
pub fn safe_folder(path: &str) -> bool {
    whole_path(path) && !path.contains(".{")
}

/// What to look for on the disks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Search {
    /// Every one of these, in lower case, is in the name.
    pub words: Vec<String>,
    /// Endings without the dot; empty for any.
    pub kinds: Vec<String>,
    pub folders_only: bool,
    pub most: usize,
    /// Names that are spelled a little differently count too, and those that have most of the words.
    pub near: bool,
    /// A name that sounds the same counts: "cloud" and "Claude" are one word to the ear.
    pub alike: bool,
    /// Only on these disks, like "D:"; empty for all of them.
    pub within: Vec<String>,
}

impl Search {
    /// Do the words fit this name? Not the endings, nor whether it is a folder.
    pub fn takes(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.words.iter().all(|w| name.contains(w.as_str())) || self.alike && self.sounds_like(&name) || self.near && self.close(&name)
    }
    /// The whole name, without its ending, sounds like the words but is written in another way.
    pub fn sounds_like(&self, name: &str) -> bool {
        let stem = name.rsplit_once('.').map_or(name, |(a, _)| a);
        let (a, b): (Vec<&str>, Vec<&str>) = (stem.split_whitespace().collect(), self.words.iter().map(String::as_str).collect());
        a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| a == b || alike(a, b)) && a != b
    }
    /// A slip in the spelling, or one word too many: "claude things" still finds "Claude".
    fn close(&self, name: &str) -> bool {
        let here: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).collect();
        if self.words.iter().all(|w| near(w, name).is_some() || here.iter().any(|h| alike(h, w))) {
            return !self.words.is_empty();
        }
        let n = self.words.len();
        let whole = self.words.iter().filter(|w| w.chars().count() >= 4 && here.contains(&w.as_str())).count();
        n >= 2 && whole >= if n <= 3 { n - 1 } else { n.div_ceil(2) }
    }
}

/// Two words that a person can hardly tell apart when they hear them.
pub fn alike(a: &str, b: &str) -> bool {
    fn bones(w: &str) -> String {
        let w = w.to_lowercase().replace("ph", "f").replace("ck", "k").replace("qu", "k");
        let w = w.strip_suffix('e').unwrap_or(&w);
        let (mut out, mut vowel) = (String::new(), false);
        for c in w.chars() {
            let after = std::mem::replace(&mut vowel, "aeiouy".contains(c));
            let c = match c {
                // Where the vowels are matters ("cold" is not "cloud"), and whether they are bright or dark ("Clyde").
                'a' | 'e' | 'i' | 'o' | 'u' | 'y' if after => continue,
                'a' | 'o' | 'u' => 'a',
                'e' | 'i' | 'y' => 'i',
                'h' | 'w' => continue,
                'c' | 'q' => 'k',
                'z' => 's',
                c => c,
            };
            if !out.ends_with(c) {
                out.push(c);
            }
        }
        out
    }
    let (x, y) = (a.chars().count(), b.chars().count());
    let ends = |w: &str| w.chars().filter(|c| "aeiou".contains(*c)).count();
    x.min(y) >= 4 && x.abs_diff(y) <= 2 && ends(a).abs_diff(ends(b)) <= 1 && bones(a).chars().filter(|c| !"ai".contains(*c)).count() >= 3 && bones(a) == bones(b)
}

/// How many letters differ between `word` and the part of `name` that is most like it, when they are few enough for a slip
/// of the finger or the ear. Short words have to be there as they are. Both in lower case.
pub fn near(word: &str, name: &str) -> Option<usize> {
    if name.contains(word) {
        return Some(0);
    }
    let w: Vec<char> = word.chars().collect();
    let most = match w.len() {
        0..=3 => return None,
        4..=7 => 1,
        8..=12 => 2,
        _ => 3,
    };
    // The match may begin and end anywhere in the name.
    let mut row: Vec<usize> = (0..=w.len()).collect();
    let mut best = w.len();
    for c in name.chars() {
        let mut last = row[0];
        for i in 1..=w.len() {
            let here = (last + (w[i - 1] != c) as usize).min(row[i] + 1).min(row[i - 1] + 1);
            last = std::mem::replace(&mut row[i], here);
        }
        best = best.min(row[w.len()]);
    }
    (best <= most).then_some(best)
}

/// A file or folder that was found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FoundFile {
    pub path: String,
    pub folder: bool,
    pub bytes: u64,
    /// Seconds since 1970, UTC.
    pub changed: u64,
}

/// What can be asked about the computer itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fact {
    Disks,
    Memory,
    Battery,
    /// Windows version, processor, graphics and memory size.
    System,
    /// Programs using the most memory.
    Busy,
    /// The time of day and the date.
    Time,
}

/// Whether the person's own mouse, keyboard and front window may be used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    /// UI Automation patterns and window messages only. Fails with `NeedsFront` when that is not possible.
    #[default]
    Background,
    /// May bring the window forward and send real input.
    Front,
}

/// How to put back what one action changed. `None` from an action means it cannot be undone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Undo {
    /// `before` and `after` stay in memory and are never written to a log.
    Text { target: Target, before: String, after: String },
    Toggle { target: Target, was_on: bool },
    Select { target: Target, before: String },
    /// Closes a window that DeepDive itself opened, only with an ordinary close request.
    Close { window: WindowId, app: String },
    Activate { window: WindowId },
    /// The app's own undo, used only while the same window still has the focus.
    Keys { window: WindowId, keys: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Done {
    pub way: Way,
    pub undo: Option<Undo>,
    pub took_ms: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ready {
    Settled,
    /// Still changing when time ran out, for example a video or a spinner.
    StillChanging,
    /// Windows says the program is not responding.
    NotResponding,
    Closed,
    Stopped,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScreenError {
    /// The control moved, changed or vanished since the snapshot. Take a new one and retry once.
    Stale,
    NeedsFront,
    /// Another window of the same app, such as a dialog, has to be answered first.
    Blocked,
    /// The action was sent but whether it worked could not be told. Never repeat it automatically.
    Unknown(String),
    /// A rule that must hold whatever was asked, for example a password field.
    Refused(String),
    Closed,
    /// Nothing was changed.
    Failed(String),
}

impl fmt::Display for ScreenError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Stale => write!(f, "the control changed before it could be used"),
            Self::NeedsFront => write!(f, "this control only works with its window in front"),
            Self::Blocked => write!(f, "another window of this app needs an answer first"),
            Self::Unknown(why) => write!(f, "it may or may not have worked: {why}"),
            Self::Refused(why) | Self::Failed(why) => write!(f, "{why}"),
            Self::Closed => write!(f, "the window has closed"),
        }
    }
}
impl std::error::Error for ScreenError {}

/// Reads and drives windows. Lives on one worker thread.
/// Why there is no picture of a window whose controls give no answer.
pub const UNCHECKED: &str = "it could not be checked whether it shows a password";
/// Why nothing was typed into a window that does not tell where the cursor is.
pub const UNKNOWN_FOCUS: &str = "it could not be checked where that would go";

pub trait Screen {
    /// The window the person used last, other than DeepDive's own.
    fn front(&mut self) -> Option<Window>;
    fn windows(&mut self) -> Vec<Window>;
    /// Looks through all disks, likely places first. `found` gets each one at once. True when everything was looked at.
    fn find_files(&mut self, _: &Search, _limit_ms: u32, _stopped: &(dyn Fn() -> bool + Sync), _found: &mut dyn FnMut(FoundFile)) -> bool {
        true
    }
    /// What is directly in a folder, by name. Nothing is opened.
    fn inside(&mut self, _folder: &str) -> Vec<FoundFile> {
        vec![]
    }
    /// One short sentence or a few lines.
    fn fact(&mut self, _: Fact) -> Result<String, ScreenError> {
        Err(ScreenError::Failed("this is not known here".into()))
    }
    fn apps(&mut self) -> Vec<String>;
    fn snapshot(&mut self, window: WindowId) -> Result<Snapshot, ScreenError>;
    /// What this one window looks like, as a JPEG in base64, small enough to send to a model. Never written down anywhere, and
    /// refused while a password field is shown.
    fn picture(&mut self, _window: WindowId) -> Result<String, ScreenError> {
        Err(ScreenError::Failed("pictures cannot be taken here".into()))
    }
    /// The same when it could not be found out whether a password is shown (`UNCHECKED`) and the person said yes to it.
    fn picture_unchecked(&mut self, window: WindowId) -> Result<String, ScreenError> {
        self.picture(window)
    }
    /// Where on the screen a place of a picture is, in thousandths of the window.
    fn spot(&mut self, _window: WindowId, _x: u32, _y: u32) -> Option<(i32, i32)> {
        None
    }
    /// What the window itself says is at that place of the screen. One that does not tell what is in it may still tell this.
    fn under(&mut self, _window: WindowId, _at: (i32, i32)) -> Option<Element> {
        None
    }
    fn act(&mut self, window: WindowId, action: &Action, way: Way) -> Result<Done, ScreenError>;
    fn undo(&mut self, undo: &Undo, way: Way) -> Result<(), ScreenError>;
    /// What a field or label says right now, for a check the person asked for. Refuses password fields.
    /// The answer is shown or compared, never logged.
    fn read(&mut self, window: WindowId, element: &Element) -> Result<String, ScreenError>;
    /// Sleeps until something in the window changes, without polling. False when time ran out or it was stopped.
    fn wait_change(&mut self, window: WindowId, limit_ms: u32, stopped: &dyn Fn() -> bool) -> bool;
    /// Returns once the window has finished reacting, checking `stopped` often.
    fn wait_ready(&mut self, window: WindowId, limit_ms: u32, stopped: &dyn Fn() -> bool) -> Ready;
    /// Waits for a window that was not in `before`, for example after a launch. None as soon as an older window of `app` has
    /// come to the front instead, which is what a program does that was running already.
    fn wait_window(&mut self, before: &[WindowId], app: &str, limit_ms: u32, stopped: &dyn Fn() -> bool) -> Option<Window>;
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// "system", "user" or "assistant".
    pub role: String,
    pub content: String,
    /// A JPEG in base64 that belongs to the words. Only for a model whose `Skills::sees` is set.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub picture: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skills {
    /// Can hold a conversation and plan several steps. The 0.8B model cannot do this reliably.
    pub plans: bool,
    /// Runs on this computer, so nothing on screen leaves it.
    pub local: bool,
    /// Understands pictures.
    #[serde(default)]
    pub sees: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    /// Index into the options that were offered; `None` when nothing fits.
    pub index: Option<usize>,
    /// Share of probability among the options, or the model's stated confidence, from 0 to 1.
    pub confidence: f32,
    /// True when `confidence` comes from the model's own probabilities. A confidence the model merely states
    /// is much less reliable and is never enough by itself.
    pub measured: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ModelError {
    NotRunning(String),
    /// The key is missing or was refused. Never contains the key.
    Key(String),
    Stopped,
    Failed(String),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::NotRunning(s) | Self::Key(s) | Self::Failed(s) => write!(f, "{s}"),
            Self::Stopped => write!(f, "stopped"),
        }
    }
}
impl std::error::Error for ModelError {}

pub trait Model: Send + Sync {
    fn label(&self) -> String;
    fn skills(&self) -> Skills;
    /// Picks which option the request means. `window` is the window title.
    fn choose(&self, request: &str, window: &str, options: &[String]) -> Result<Choice, ModelError>;
    /// A quick decision that has nothing to do with a control: which of `options` answers `question` about `about`? Only models
    /// made for deciding take these; with any other one the caller goes on without.
    fn weigh(&self, _question: &str, _about: &str, _options: &[String]) -> Result<Choice, ModelError> {
        Err(ModelError::Failed("this model does not take quick decisions".into()))
    }
    /// `piece` gets text as it arrives and returns false to stop early.
    fn chat(&self, messages: &[Message], max_tokens: u32, piece: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError>;
    /// Does better when it only picks among the moves there are than when it thinks up the next step by itself. True for models
    /// that run on this computer.
    fn guided(&self) -> bool {
        false
    }
    /// The same as `chat`, with the answer held to a JSON schema where the service can do that. Check the answer all the same.
    fn chat_as(&self, messages: &[Message], max_tokens: u32, _shape: &serde_json::Value, piece: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError> {
        self.chat(messages, max_tokens, piece)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Changes nothing.
    #[default]
    Preview,
    /// Points at the control and leaves it to the person.
    Guide,
    Live,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Ready,
    Listening,
    Thinking,
    Waiting,
    Acting,
    Asking,
    Speaking,
}

pub type JobId = u32;

/// From the worker to whatever is showing progress: the island, the command line, or an API client.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    State { state: State },
    Following { window: Option<Window> },
    Heard { text: String, confidence: f32 },
    /// What was understood so far while the person is still talking. It may change with every word; `Heard` is what counts.
    Hearing { text: String },
    /// The person tries out the name: what was heard this time, and whether it would wake DeepDive. With nothing heard the
    /// text is empty and the trying is over.
    NameHeard { text: String, ok: bool },
    /// The person said the name. The island answers with `Command::Listen`, as if the microphone had been pressed.
    Woken,
    /// Microphone loudness from 0 to 1, for the listening animation.
    Loudness { level: f32 },
    Started { job: JobId, request: String, background: bool, tag: String },
    Step { job: JobId, number: u32, of: u32, text: String },
    /// The steps still to come after the one just begun, as far as they are known.
    Ahead { job: JobId, steps: Vec<String> },
    /// `sure` is absent when the words matched exactly.
    Chose { job: JobId, what: String, sure: Option<f32> },
    /// Where the companion cursor should go, in screen pixels.
    Point { job: JobId, rect: Rect, label: String },
    Note { job: JobId, text: String, problem: bool },
    /// `ask` is unique for as long as DeepDive runs; only an answer carrying it counts.
    Ask { job: JobId, ask: u64, question: String, reason: String },
    /// A piece of a spoken or written answer.
    Reply { job: JobId, text: String, last: bool },
    Finished { job: JobId, ok: bool, can_undo: u32 },
}

/// What a spoken sentence is for, which decides its mood.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    #[default]
    Plain,
    /// Something is done.
    Glad,
    /// The person has to decide.
    Asking,
    /// Something went wrong.
    Sorry,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum From {
    /// Another program, through MCP or the local API. The safe assumption when nothing is said.
    #[default]
    Program,
    /// The person, through the island or the command line.
    Person,
}

/// From the person to the worker. `Answer` is accepted only from the island or the command line, never from a link.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Command {
    Run {
        request: String,
        mode: Mode,
        window: Option<WindowId>,
        background: bool,
        #[serde(default)]
        from: From,
        /// Chosen by the sender and repeated in `Event::Started`, so it can recognise its own job.
        #[serde(default)]
        tag: String,
    },
    /// Opens a file that the person picked from a list in DeepDive's own window, or only shows it in its folder. The usual
    /// rules decide whether it may be opened. Links never forward it.
    File { path: String, show: bool, mode: Mode },
    /// Opens the app with exactly this name, picked from a list in the same way. The name is never read as a request.
    App { name: String, mode: Mode },
    Answer { ask: u64, yes: bool },
    Stop { job: Option<JobId> },
    /// Undoes the last `count` actions, newest first. Only the person may ask; links never forward it.
    Undo { count: u32 },
    Listen { on: bool },
    /// Reads something aloud with the voice chosen in the settings, also when answers are not read aloud.
    TryVoice,
    /// Listens for this name for a while and reports each try with `Event::NameHeard`; `None` stops. Nothing is woken by it.
    TryName { name: Option<String> },
    Reload,
    Quit,
}

#[cfg(test)]
mod near_tests {
    #[test]
    fn slips_but_not_other_words() {
        use super::near;
        assert_eq!(near("cypberpunk", "cyberpunk 2077"), Some(1));
        assert_eq!(near("cyberpunk", "cyberpunk2077"), Some(0));
        assert_eq!(near("resme", "my resume.pdf"), Some(1));
        for (w, n) in [("wwe", "web"), ("taxes", "photos"), ("invoice", "voices of 2020"), ("cypberpunk", "steampunk"), ("", "x")] {
            assert!(w.is_empty() || near(w, n).is_none(), "{w} {n}");
        }
    }
}

#[cfg(test)]
mod address_tests {
    use super::safe_address;

    #[test]
    fn only_places_that_cannot_run_anything() {
        for ok in ["https://example.com/a?b=%20c#d", "http://localhost:8080/", "shell:Downloads", "ms-settings:", "ms-settings:network-wifi", "ms-screenclip:"] {
            assert!(safe_address(ok), "{ok}");
        }
        for bad in [
            "", "file:///c:/windows/system32/calc.exe", "c:\\windows", "shell:Startup", "shell:AppsFolder\\x", "ms-settings:x?y", "javascript:alert(1)", "https://", "https://good.com@evil.com/", "https://a b",
            "https://a.com/\"&calc", "ms-msdt:/id", "search-ms:query=x", "https:/a.com", "https://a.com\\b", "cmd",
        ] {
            assert!(!safe_address(bad), "{bad}");
        }
    }
}
