# DeepDive

Drives Windows apps from plain instructions, using a small model that runs on this computer, or one you choose.
It has the same goal as OpenAI's Skydive, which runs on Windows and macOS, but is a separate design:
Skydive's internals are not public.

There are two versions. The one in `bin` is written in Rust and is the one to use. The first one, in Python, is kept
further down for comparison.

## Using it

Open `bin\deepdive-app.exe`. A small pill with a round window, the porthole, appears at the top of the screen. What it is doing
shows in the porthole.

- **Press the microphone** on the pill and speak. It stops when you pause. Or **hold Ctrl+Shift+Space** while you speak; a tap is for typing.
  The microphone is open only while it says "Listening".
- **While you type**, apps and files that fit appear below. Choose with the arrow keys and Enter, or click. Enter alone does what the
  first line says.
- **Preview** changes nothing, **Guide** points, **Live** really does it. It starts in Preview.
- Esc twice always stops it. During a live run, so does moving the mouse or pressing a key.
- After a preview, **Do it** carries out what was just shown, without changing the mode.
- When nothing on screen fits, it says so and offers to look it up on Google. It asks first, because that sends your words there.
- When it is not clear what you mean ("open studio" with two such apps), it asks back. Answer with **Speak** or **Type**.
- Risky or unsure steps wait for **Go ahead**. A yes counts for one action only, and cannot be given by voice.
- `undo that` puts back the latest change. What cannot be undone, such as a pressed Send button, says so.
- "In the background" works without your mouse, keyboard or front window.

Things to say or type:

| Example | What happens |
|---|---|
| `open notepad then type 'hello'` | several steps, in order |
| `go to google and search for red shoes`, `play kesariya on youtube` | opens that search in your browser |
| `go to NTES`, `visit example.com`, `open downloads` | opens a website or a folder |
| `find a file named WWE`, then `open the second one`, `show it in its folder`, `keep looking` | searches the names of files on all disks |
| `type hello in Notepad`, `click Seven in Calculator` | opens the app first if it is not open |
| `how much space is left`, `is VLC installed`, `what is using the most memory`, `what do you know about my computer` | answers from Windows, without a model |
| `what is fastmcp` | answers from the model; the small one is often wrong, and says so |
| `open bluetooth settings`, `set the volume to 30%`, `pause the music`, `minimize this window` | Windows itself |
| `click Export then wait for Export finished` | waits for the app instead of guessing |
| `tell me when Status says done` | watches in the background, without using the model |
| `check that Name says Bob` | passes or fails, for testing your own apps |
| `save that as morning setup`, later `morning setup` | a routine, stored as readable text |

Whole tasks ("book me a flight") and questions about a window need a larger model, chosen under Settings, Models: Ollama,
OpenRouter, LM Studio, llama.cpp, Hugging Face, anything with OpenAI's API, Anthropic, or OpenJarvis. Nothing read from the screen goes
to a model on the internet until you switch that on; a plain question goes to the model you chose either way. Keys are kept in
`%LOCALAPPDATA%\DeepDive\keys.dat`, encrypted by Windows so that only your account on this computer can open it.

**To add a model**: Settings, Models, Add a model, then choose the company. Paste the key, search for a model or type its exact name,
such as `moonshotai/kimi-k3.2-flash` for OpenRouter, and press **Test and add**. The test sends one short made-up request and shows
how long the answer took, or the company's own reason why it failed. Every model you have added has a **Test** button too. For whole tasks also switch on
"Send what is on the screen".

Some models, marked "cannot write", only pick from a list. They can choose what to click, but not plan or answer.

**When a model fails**, from any company and for any reason (no internet, no credit, a wrong name), DeepDive says why and goes on
with the model on this computer. That one answers and picks controls, but is too small for whole tasks. Another local model can
step in instead, under "When one of these fails".

It looks for files by name, not by what is in them, and not on a linked phone or in folders kept only in the cloud. Programs,
scripts, shortcuts and installers it finds are only shown in their folder, never opened.

### Its voice

Switch on **Speak answers aloud** under Settings, Voice, and choose who speaks. **Hear it** plays a sample.

| Mood | Voice |
|---|---|
| Fits the moment | Grace answers, Iris asks, Martha brings good news, Eleanor tells of problems |
| Soothing, Gentle, Hushed, Newsreader, Serious, Grandmotherly | always Grace, Serena, Iris, Martha, Eleanor or Edith, a little quicker or slower with the news |
| Windows' own voice | the one chosen in Windows |

These are the women of [KittenTTS 2 Nano](https://huggingface.co/KittenML/kitten-tts-2-nano), made on this computer without the
internet. That small model has no switch for moods, so a mood is the woman whose character suits it, and her pace. Their big
model does have one, but needs 1.4 GB more to download. They speak English; other languages, and letters they cannot read, go to
Windows' voice. Everything is in `voices`; without that folder DeepDive uses Windows' voice.

From a terminal, `bin\deepdive.exe --help` lists everything, including `look --json`, `history`, `doctor` and `mcp` for other
AI agents. [app/docs/openjarvis.md](app/docs/openjarvis.md) explains OpenJarvis, [app/DESIGN.md](app/DESIGN.md) how it is built.

### Measured on a Ryzen 5 4600H with a GTX 1650

| | |
|---|---|
| DeepDive itself, idle | 1.8 MB, 0 to 0.1% CPU; about 4 MB after work |
| The pill, panel and pointer alone, moving | 1.4 to 2.8 MB, 0.5 to 1.9% CPU, 120 frames a second |
| DeepDive itself, working | 4 to 6 MB, 2.8% CPU |
| While it looks for a file, a few seconds | 4.6 MB, about 13% CPU |
| Speech helper, only while needed | 14 to 19 MB; 60 to 80 MB with a KittenTTS voice |
| Bundled model, while loaded | about 1 GB of graphics memory |

Memory is the private working set, the number Task Manager shows.

### Not tested yet

A person's voice, the microphone and speakers; OpenRouter or any other cloud model with a real key, Ollama, LM Studio or OpenJarvis for real (only stand-ins);
more than one monitor; screen readers. How the KittenTTS voices sound to a person: Windows' speech recogniser understood Grace, Iris and
Martha word for word, or nearly, and Serena least.

### Building it

```powershell
cargo build --release -p deepdive --manifest-path app\Cargo.toml
```

Then copy `deepdive.exe` and `deepdive-app.exe` from `app\target\release` to `bin`. `cargo test --workspace` in `app` runs the tests.

## The Python version

```powershell
python -m deepdive "open notepad then type 'hello'"
```

That shows a preview. It needs Python and nothing else from pip.

| Add | What it does |
|---|---|
| `--live` | really does it; moving the mouse or pressing a key stops it |
| `--guide` | points at the control on screen and leaves it to you |
| `--voice` | you speak instead of typing; it shows what it heard before doing anything |
| `--speak` | reads the outcome aloud |
| `--window "part of a title"` | chooses the window |

| Command | What it does |
|---|---|
| `python -m deepdive doctor` | checks that everything needed is in place |
| `python -m deepdive teach "wrap up" "press ctrl+s then switch to Mail"` | your own words for a request; `--app Notepad` limits it to one app |
| `python -m deepdive phrases`, `forget "wrap up"` | lists or removes them |
| `python -m deepdive replay` | timings of the last run, from `runs/` (typed text is never logged) |
| `python -m deepdive mcp` | lets other AI agents look and preview; with `--live`, act, but never on risky steps |

What an MCP agent looks at is sent to that agent, which may be a cloud service.

These never need the model: open an app, switch to a window, press a key, scroll, "again", "a little more",
"scroll down two pages", next or previous tab, zoom in or out, undo, wait, and in a browser go back, go forward,
reload and new tab.

## The window

Double-click `DeepDive.pyw`. A bar opens at the bottom of the screen, and an icon appears near the clock.
It starts the model itself and stops it again when you choose Quit from the icon's menu.

- Hold **Ctrl+Shift+Space** and speak, or tap it to type. The microphone is open only while you hold the keys.
- **Preview** (the default) changes nothing, **Guide** points at the control, **Live** really does it.
- It works in the window you used last, whose name it shows. Risky or unsure steps wait for **Go ahead**.
- If it is not sure what it heard, the words go in the box for you to check instead of running.
- **Stop** or Esc twice stops it. During a live run, so does moving the mouse or pressing any key. Drag the three lines to move the bar.

## How it works

1. **Split.** The request is cut into steps on words like "then" and "and". No model is used.
2. **Look.** Windows UI Automation lists the controls in the window as text. No screenshots are taken.
3. **Choose.** If the words match one control's name exactly, that is the one. Otherwise the model sees up to
   20 controls and writes the name of one; a grammar stops it writing anything else. It is asked twice, with the
   list reversed the second time, and an answer that changes with the order counts as unsure. A yes/no question
   then checks a confident pick.
4. **Check.** Plain code decides whether to go ahead, ask you, or refuse. The model has no say in this.
5. **Act, then look again.** If the screen changed before the action, it looks and chooses once more.

It asks before pressing anything that sounds like send, delete, pay, close or OK, and whenever the model is less
than 70% sure, and before adding to text that is already there. It refuses password fields and terminals.

## The model

`start_model.ps1` expects these files:

| File | From | Size |
|---|---|---|
| `models\Qwen3.5-0.8B-Q8_0.gguf` | huggingface.co/ggml-org/Qwen3.5-0.8B-GGUF | 834 MB |
| `runtime\llama-server.exe` and its DLLs | llama.cpp build b13368, `llama-b13368-bin-win-vulkan-x64.zip` | 29.3 MB |

Start it in its own terminal and leave it running. It needs about 1 GB of video memory:

```powershell
powershell -ExecutionPolicy Bypass -File start_model.ps1
```

Steps that name a control exactly, open an app, press a key or scroll work without the model.

## Tests

```powershell
python -m unittest tests.test_logic tests.test_features tests.test_voice tests.test_app tests.test_window
```

`test_app` and `test_window` open small windows of their own. `test_window` uses the model if it is running.

`python -m tests.eval_model` measures how often the model picks the right control on made-up screens, and keeps
the details in `logs/`. Add `--new` for the second set and `--words` for word matching without a model.
Results on a GTX 1650:

| Requests | Right control | When at least 70% sure | Time per choice |
|---|---|---|---|
| First 37 (used to choose the settings) | 29 | 27 of 28 | about 0.6 s |
| 30 newer ones (the fair test) | 23 | 17 of 19 | about 0.8 s |

## Not there yet

- Apps that do not describe their controls to Windows (many games, some drawing apps) look empty.
- Voice understands English only, and has been tested with computer speech, not yet with a person.
- It often picks something even when nothing on screen fits; most of those are caught by asking you.
- It does not plan: "book me a flight" will not work, but naming each step will.
- Risk words cover English and the common ones in seven other languages. Names in other scripts always ask.

The voices are KittenTTS 2 Nano by KittenML (Apache-2.0), run by Microsoft's ONNX Runtime (MIT). The word list and the rules for
pronouncing come from misaki by hexgrad (Apache-2.0), rewritten in Rust, with CMUdict and a small network by Peter Reid for other
words. The licences are in `voices/licences`.

The ideas of instant commands and a numbered control list are also used by Freefall (MIT), and one-pass scoring of a
short list by LocalDive (Apache-2.0). No code was copied from either.
