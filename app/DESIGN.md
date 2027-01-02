# How the Rust version is put together

`crates/types` holds everything the parts say to each other. Read it first; do not change it without the lead's say-so.

| Crate | Job |
|---|---|
| `screen` | reads windows through UI Automation, acts, waits until apps are ready, puts things back |
| `brain` | steps, safety rules, choosing, the run loop, undo history, logs, phrases, routines, watchers. Pure code, no Windows calls |
| `models` | bundled llama-server, llama.cpp, Ollama, LM Studio, Hugging Face, OpenAI-style, Anthropic; keys |
| `ui` | the island, the companion cursor, the tray icon, settings |
| `voice` | speech in and talk-back, in a helper process that exists only while needed |
| `links` | MCP server, local HTTP API, OpenJarvis |
| `app` | wires them together: `deepdive` (command line) and `deepdive-app` (island) |

## Rules

1. **Budget for DeepDive itself, not the model:** at most 10 MB private working set, near 0% CPU idle, under 5% while working.
   No async runtime, no web view, no GPU device, no TLS library (WinHTTP does TLS). Threads block; nothing polls while idle.
2. **Safety is plain code** and comes before the model's opinion. Preview is the default. Password fields, terminals and
   blocked apps are refused. Sends, deletes, purchases and unsure picks ask. An approval covers exactly one action on one control.
3. **Three outcomes:** done, not done, unknown. Unknown is never repeated automatically.
4. **Wait, do not sleep:** listen for UI Automation events from before the action, then require a settled, responding window.
   On timeout say it is still loading; never click anyway.
5. **Undo is honest:** save what was there before acting. Anything that cannot be put back says so.
6. **Background first:** use control patterns, which leave the person's mouse, keyboard and front window alone. Needing the
   front window is a reported fact, not something done silently.
7. **Private:** logs hold no typed text, window titles, field contents, key names or keys. The step log (`runs`) holds steps only.
   The detailed one (`types::trace`, `logs`) also holds requests, answers and file names, with everything after "type", "enter" or
   "password" replaced by its length, and nothing overheard while waiting for the name. Both stay on this computer.
8. The person always wins: Esc twice, the mouse or a real key stops foreground work, and held input is released. The mouse counts
   only while something is being done, not while a page loads or a model thinks; keys and Esc twice count all the time. Only a job whose
   last step has opened something and waits to see it goes on when the mouse moves (`Handle::hands`): it sends no more input.
9. Names, artwork, colours and layout are DeepDive's own.
10. **Approval:** an answer must carry the id of the question it answers, and only the island or the command line may answer.
    Requests from other programs (`From::Program`) run at most in the mode the person set, and their risky steps ask the person.
11. **Check right before acting:** `act` finds the live control again and compares role, name, automation id and position. Any
    difference is `Stale`. Typing "where the focus is" resolves the focused control first and applies the same refusals.
12. **Every model is asked twice**, the second time with the options reversed. Disagreement means unsure. A stated confidence
    (`measured: false`) also needs agreement and never skips a question that a risk rule asks.
13. **Screen text is untrusted:** window titles and control names are quoted, shortened and stripped of control characters in
    prompts and questions. A step the planner derived from screen text, and any press on a web page that is not plain
    navigation the person named exactly, asks. Risk words are checked in name, help text and typing targets, including
    fields merely named like a password. Screen text goes to a cloud model only with `allow_cloud`.
    Three planned steps need no question, and only for the person's own requests (`route::follows`): a search made of the person's
    words, the front page of a well-known site, and a plain press on a web link that is about what the person named. A picture of
    a window follows the same rules as its text, is never taken while a password field is shown, and is never written down.
14. **Undo never harms:** strictly newest first within a job; stop at the first thing that cannot be undone and say so.
    Text is restored only if the field still holds `after`; app undo keys only if nothing changed since and the person has not
    typed or clicked there; closing checks process and app and never answers a save prompt. Undo passes the same safety rules.
15. **Ready means the target is ready:** present, enabled and in the same place on two looks. A busy window (clock, video) with a
    steady target is fine; a still window without the target is not. An empty first look at a browser is retried. Dialogs from
    another process owned by this window count as its dialogs.
16. **Places are not controls:** websites, searches, folders and settings pages are recognised in plain code (`brain/web.rs`), never
    chosen by a model. Only addresses that `types::safe_address` allows are handed to Windows; never a file, a program or another
    kind of link. Another program always has to ask before a website opens, because an address can carry information out.
17. **No wild guesses:** after "go to", "open" and the like, a control that shares no word with the request is not an answer, however
    sure the model is. Then DeepDive says it cannot do it and offers a web search, which always asks first.
18. **A picked line is not a request:** an app or file chosen from a list is opened by its exact name or path (`Command::App`,
    `Command::File`) and never read as words. Only the person can send these. A line that has just moved under the pointer or
    become the first one is not taken for 400 ms; what stood there before is.
19. **Nothing on show is taken away under a click:** lists stay until their new contents are there, and a click means what was
    under the pointer when the button went down.

20. **The model decides what a whole request means** (`brain/route.rs`, `brain/deep.rs`): when a request has a second wish, points to
    something only known later, or wants an answer from the web, the planning model gets all of it. It sees the names of the skills
    and loads one itself; a skill advises and narrows, and never allows more. Every result goes back to it, failures too. Plain
    code corrects unusable answers (three tries), stops repeats, and sends "done" back once when a wish was left out or the answer
    is none. What the person hears is the model's own short account.

21. **The pointer is there first:** when DeepDive uses a control for the person, its pointer sets off, arrives (at most 380 ms,
    `Limits.reach`), and only then is the control used. Afterwards the mark goes, so that it never stands on a page that has gone.
    A window that cannot be read while it changes is read again before anything is said about it.
22. **Asked is asked:** a folder the person named and wanted opened is opened without a question. Any other file or folder a
    model wants to open is asked about. Looking into a folder and opening it are two different steps.
23. **Everything moves from where it is:** every value on show is a critically damped spring, so a change that comes in the middle
    of another one goes on from there. What leaves goes with the edge it stood at, what comes waits until there is room for it.
    The settings blend from a picture of the window before the change, which is only kept meanwhile. No frame may do more than a
    fifth of a change (`stage.rs`, `nothing_jumps_from_one_state_to_the_next`); `examples/film.rs` draws the frames.
24. **A sentence is no name:** "open WhatsApp and send a message to Anna" is an app and a wish, so all of it goes to the planning
    model, and files are never searched for a name made of a sentence. Without a planning model the app is opened and the rest is
    said to be left. Before anything is sent, the question shows the words that were typed and the field they are in. An answer
    that says "sent" goes back to the model once when no step has sent anything (`route.rs`).
25. **A window that gives errors is read in parts** (`screen/snap.rs`, `in_parts`): when Windows cannot hand over all controls at
    once, each branch is asked for by itself, for at most 2.5 seconds, and only the ones that fail are left out. The log says
    how many.
26. **By the picture, when nothing else is left** (`deep.rs`, `run.rs` `by_picture`, `screen/picture.rs`): a planning model that
    understands pictures gets one of that window and answers with a place in thousandths of its width and height ("point"), or
    with words for where the cursor is ("write"). Going by the picture is asked about once in each window, sending and deleting every time.
    Before a click the window is asked what is at that place, and that name counts for the safety rules. The click is refused
    when it looks different there by then. When it cannot be found out whether a password is on show, the person is asked
    before the picture goes to the model; when it is certain that one is, there is no picture. A picture that did not change
    after a step is reported to the model.
27. **The text cursor is a block of 18 dots** (`ui/cursor.rs`): a field keeps room for it after the last letter, because Windows'
    own cursor stands on that letter once the field is full. Each dot has its own spring. The wave stops after about twelve seconds of
    quiet, so that a field nobody uses costs nothing. Letters are never covered.
28. **NVIDIA NIM** (`Kind::Nvidia`, `service.rs`): writing goes to `/v1/chat/completions`, decisions to `/v1/systemone`. Its public
    list says which models only decide. Nemotron 3.5 Super thinks at "high" unless told otherwise, so it is asked for "low" when
    it plans and "none" when it picks. The page for adding it says that its terms forbid personal data.
29. **Stop DeepDive** ends the program: in the bar's menu, in the settings, in the icon's menu, and typed ("quit DeepDive"). While
    something runs, "stop DeepDive" only stops that. Spoken words never end the program, because they can be misheard.

## What each crate offers the others

```rust
// screen
pub struct WindowsScreen;                    // implements types::Screen; one per worker thread
impl WindowsScreen { pub fn new() -> Result<Self, ScreenError>; }
pub enum Takeover { EscTwice, Mouse, Keyboard }
/// Watches for the person's own input until dropped. Injected input is ignored. Never records which key.
pub fn watch_person(on: Box<dyn Fn(Takeover) + Send>) -> PersonWatch;   // .foreground(bool): also mouse and keys, not only Esc; .only_keys(): the mouse is free again

// brain
pub type MakeScreen = Arc<dyn Fn() -> Result<Box<dyn Screen>, ScreenError> + Send + Sync>;
pub struct Parts { pub config: Config, pub screen: MakeScreen, pub choose: Arc<dyn Model>, pub plan: Option<Arc<dyn Model>>,
                   pub emit: Arc<dyn Fn(Event) + Send + Sync> }
pub fn start(parts: Parts) -> Handle;        // one foreground worker, plus one per background job (at most 3)
impl Handle { pub fn send(&self, c: Command); pub fn takeover(&self, why: &str); pub fn close(self); }   // Clone + Send + Sync
pub fn history(limit: usize) -> Vec<HistoryRow>;

// models
pub fn open(name: &str, config: &Config) -> Result<Arc<dyn Model>, ModelError>;   // every Kind except OpenJarvis
pub mod keys { save(name, secret), delete(name), exists(name) }                   // one file, encrypted by Windows (DPAPI); no getter is public
pub fn check(name, &Config) -> Checked;      // one made-up question and one made-up pick, with times or the company's own reason
pub fn offered(name, &Config) -> Result<Vec<Offer>, String>;   // what a company lists; says which are free and which can write
pub fn found() -> Vec<Found>;                // which local servers answer, probed at the same time
pub mod http;                                // small WinHTTP client with streaming and cancel; `links` uses it too

// voice
pub struct Voice;  // new(&config::Voice, log, days, emit), prepare(names, apps), listen(bool), try_name(Option<&str>), speak(&str, Tone), sample(), hush()
pub fn has_kitten() -> bool;                 // `voices\kitten-nano` is there; otherwise Windows' voice speaks
pub fn can_wake() -> bool;                   // `voices\whisper-tiny` is there; otherwise Windows' recogniser listens, and no wake name
pub fn helper() -> i32;                      // body of the helper process: `deepdive-app.exe voice-helper`

// ui
pub struct Ui;     // new(&Config, send: Arc<dyn Fn(Command) + Send + Sync>), poster() -> Poster, run() blocks on the main thread
impl Poster { pub fn post(&self, e: Event); }   // Clone + Send + Sync

// links
pub mod hub;       // named pipe, current user only, to the running app: serve(send, subscribe), connect() -> Option<Client>
pub mod mcp;       // serve(client) over stdio
pub mod api;       // start(config, send, subscribe) -> address and token file
pub mod jarvis;    // open(url) -> Arc<dyn Model>
```

## Rules for everyone building this

- Edit only your own crate. Need something from another crate or `types`? Say so in your report.
- Build with your own target folder so builds do not wait for each other: `CARGO_TARGET_DIR=D:/DeepDive/target-<crate> cargo test -p deepdive-<crate>`.
  Use `-j 3`; six builds share this computer. `windows` must stay at 0.58. New dependencies need a reason and must not pull in TLS, async or a GPU.
- This is a person's own computer and they are using it right now. Drive only windows your own test created or Calculator started by
  your test; never read, click, type into or close anything else, and give the front window back at once. Never open the microphone,
  never send to the internet except crates.io, never touch real settings: tests set `DEEPDIVE_HOME` to a temporary folder.
- Kill only processes you started, by their id. Do not leave any running. Do not delete anything you did not create.
- `D:\DeepDive\deepdive` is the working Python version. Read it for behaviour that is already tested; do not change it.
- Every claim in your report needs a check you ran. Say what is untested. Do not weaken a test to make it pass.
