# DeepDive

Drives Windows apps from plain instructions, using a small model that runs on this computer, or one you choose.
It has the same goal as OpenAI's Skydive, which runs on Windows and macOS, but is a separate design:
Skydive's internals are not public.

**Website, with pictures, benchmarks and limits: https://kanha02052002.github.io/DeepDive/**

With a 1.2 GB model on a home PC (Qwen3.5 2B), it finished 21 of 36 whole tasks in our own test on a made-up desktop, one run each.

There are two versions. The one in `app` is written in Rust and is the one to use. The first one, in Python, is kept
further down for comparison.

## Getting it

**[Download DeepDive for Windows](https://github.com/Kanha02052002/DeepDive/releases/latest/download/DeepDive-windows.zip)** (zip, about 1.3 GB, with the small model and the voices).

1. Right-click the file, choose **Extract All**, and keep everything in the new `DeepDive` folder together.
2. Open `deepdive-app.exe`. Windows may say it protected your PC, because DeepDive is not signed yet: choose **More info**, then **Run anyway**.
3. For whole tasks, open Settings, Models, and set **Planning and answering** to **Included with DeepDive**. Until you choose a
   model there, DeepDive only does steps you spell out.

If the model or the voices do not start, install [Microsoft's Visual C++ runtime](https://aka.ms/vs/17/release/vc_redist.x64.exe).

### Building it instead

You need Windows 11, about 4 GB of disk space, and Git and Rust. Without them, open
PowerShell, run these two lines, and open PowerShell again afterwards:

```powershell
winget install -e --id Git.Git --source winget
winget install -e --id Rustlang.Rustup --source winget
```

1. Get the code and build it. This took 11 minutes on a busy laptop. Microsoft's C++ tools are not needed.

   ```powershell
   git clone https://github.com/Kanha02052002/DeepDive.git
   cd DeepDive
   rustup toolchain install stable-x86_64-pc-windows-gnu
   cargo +stable-x86_64-pc-windows-gnu build --release -p deepdive --manifest-path app\Cargo.toml
   ```

2. In the same folder, download the small model (1.2 GB) and llama.cpp, the program that runs it:

   ```powershell
   mkdir models, runtime -Force | Out-Null
   curl.exe -L -o models\Qwen3.5-2B-Q4_K_M.gguf https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/main/Qwen3.5-2B-Q4_K_M.gguf
   curl.exe -L -o llama.zip https://github.com/ggml-org/llama.cpp/releases/download/b13368/llama-b13368-bin-win-vulkan-x64.zip
   Expand-Archive llama.zip runtime -Force
   ```

3. Check it, then start it. Every row of the check should start with "ok"; "App: not running" is fine.

   ```powershell
   app\target\release\deepdive.exe doctor
   app\target\release\deepdive-app.exe
   ```

The model's setting is the same as in step 3 above. A build of your own has no voices yet; `tools/package.ps1` makes the complete
folder, and a tag such as `v0.2.0` makes GitHub build and publish it (`.github/workflows/release.yml`).

If a step goes wrong, [the website](https://kanha02052002.github.io/DeepDive/#get) lists the usual errors and what to do.

## Using it

Open `deepdive-app.exe`. A small square of dots appears at the top of the screen. The dots show what it is doing: a ring that
spreads while it waits, a wave while it listens, a grid that fills while it works, a question mark when it needs your yes, a check mark
when it is done, an exclamation mark when something went wrong. Brackets or a scope instead of dots, and **Hide when idle**, are under Settings, Look.

- **Press the microphone** and speak. It stops when you pause. Or **hold Ctrl+Shift+Space** while you speak; a tap is for typing.
  The microphone is open only while it says "Listening", unless you switch on the next one.
- **Call it by name**, if you like: Settings, Voice, **Listen for its name**, and choose the name. Then say "Deep Dive", or the name
  you gave it, and what you want. The microphone then stays on, but nothing leaves this computer and nothing is recorded.
  **Try the name** shows what was heard each time you say it, and lets what was misheard count as the name too.
- **Send by itself** (Settings, Voice, off at first) starts as soon as you stop talking. When it is off, words it is not sure of wait in
  the box for you to check. Anything that deletes, sends or pays asks first either way.
- **While you type**, apps and files that fit appear below. Choose with the arrow keys and Enter, or click. Enter alone, or the
  square with the arrow, does what the first line says. The last answer stays below the box while you type the next request.
- **Preview** changes nothing, **Guide** points, **Live** really does it. It starts in Preview. The word at the end of the box shows
  which one is on; press it to change it, to work in the background, to undo, or for the settings.
- Esc twice always stops it. During a live run, so does pressing a key, and moving the mouse while it is just doing something. While
  a page loads or a model thinks, the mouse is yours.
- Its pointer goes to a control before it uses it, so you see what comes next.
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
| `turn it off`, `do that again`, `the other one`, `no, I meant Italic` | goes on from what was just done, for two minutes |
| `wait, stop`, `don't do that`, `actually click Italic instead` | stops what is running, or does the other thing instead |
| `save that as morning setup`, later `morning setup` | a routine, stored as readable text |
| `go to Google and search for the chess club, and open its Instagram page as well` | the planning model works it out step by step: it looks, acts, reads the result and tells you briefly what it found |
| `what's in the folder Movies`, then `open it` | lists what is in it; a folder you name and want opened opens without a question |

Whole tasks like these two and questions about a window need a model chosen under Settings, Models, **Planning and answering**.
The small one on this computer works and keeps everything here, but fails more often (15 of our 36 test tasks). Larger ones can come from Ollama, OpenRouter, LM Studio, llama.cpp, Hugging Face, anything with OpenAI's API, Anthropic, or OpenJarvis. Nothing read from the screen goes
to a model on the internet until you switch that on; a plain question goes to the model you chose either way. Keys are kept in
`%LOCALAPPDATA%\DeepDive\keys.dat`, encrypted by Windows so that only your account on this computer can open it.

**To add a model**: Settings, Models, Add a model, then choose the company. Paste the key, search for a model or type its exact name,
such as `moonshotai/kimi-k3.2-flash` for OpenRouter, and press **Test and add**. The test sends one short made-up request and shows
how long the answer took, or the company's own reason why it failed. Every model you have added has a **Test** button too. For whole tasks also switch on
"Send what is on the screen".

Some models, marked "cannot write", only pick from a list. They can choose what to click, but not plan or answer.

**Quick decisions** (Settings, Models) can go to a model of their own, for example one on OpenRouter that only decides and does not write.
It picks among unclear buttons and fields, and which skill fits a request. Planning stays with the other model.

**When a model fails**, from any company and for any reason (no internet, no credit, a wrong name), DeepDive says why and goes on
with the model on this computer. When it only steps in like this, it answers and picks controls but does not take over whole tasks;
it does those when you choose it for **Planning and answering**. Another local model can step in instead, under "When one of these fails".

It looks for files by name, not by what is in them, and not on a linked phone or in folders kept only in the cloud. Programs,
scripts, shortcuts and installers it finds are only shown in their folder, never opened.

### Skills

`skills` holds one folder for each kind of task, with a `SKILL.md` that tells the planning model in plain words how to go about it: finding a
file or folder, opening someone's page, looking something up on the web, and summing up a folder. The model sees only their names
and descriptions, and opens the one that fits. A skill gives advice and narrows what may be done; it can never allow more. You can
add your own folder in the same form. A mistake in one is written to the log, and that skill is left out.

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

### How it hears you

English is understood by OpenAI's [Whisper](https://github.com/openai/whisper) "tiny.en", 42 MB, on this computer and without the
internet. It gets the names on screen as spelling hints only, so it writes what you said and does not bend it towards a button.
Your words appear while you speak, the first after about a second, and are looked at again every 1.1 to 1.4 seconds. They are only for
you to see: what counts is made from the whole recording once you stop, which takes about 0.7 seconds for a short request. Other languages
still use the recogniser that comes with Windows, which mishears much more and shows nothing while you speak.

154 sentences spoken by seven computer voices, half of them made quiet and noisy, compared with Windows' recogniser:

| | Wrong words | Whole sentences right |
|---|---|---|
| Whisper, as it is used here | 2.8% | 137 of 154 |
| Windows' recogniser, all of them clean and loud | 40.0% | 57 of 154 |

What it is not sure of goes into the box for you to check: that caught 15 of the 17 wrong ones, and 8 of the 137 right ones too.

The files belong in `voices\whisper-tiny`: `encoder_model_int8.onnx`, `decoder_model_merged_int8.onnx` (both from the `onnx` folder) and
`vocab.json` from [onnx-community/whisper-tiny.en](https://huggingface.co/onnx-community/whisper-tiny.en). Without them Windows' recogniser
is used and calling it by name is not offered.

### When something goes wrong

`%USERPROFILE%\.deepdive\logs` holds one text file a day with what each part did: `heard` and `voice` (what was understood, how sure, how
long it took), `wake` (each time something was compared with the name), `ask` and `job` (the request, its steps and what came of
them), `look` (how many controls were seen), `files` (each search and its best finds), `model` (which one, how long, what it said),
`problem` and `crash`. It stays on this computer. What you ask to type, passwords and keys are left out; your requests, the answers and names of
files are in it, so read it before you send it to anyone. **Detailed logs** under Settings, History switches it off, and
**Keep logs for** says when old days are deleted.

From a terminal, `deepdive.exe --help` lists everything, including `look --json`, `history`, `doctor` and `mcp` for other
AI agents. [app/docs/openjarvis.md](app/docs/openjarvis.md) explains OpenJarvis, [app/DESIGN.md](app/DESIGN.md) how it is built.

### Measured on a Ryzen 5 4600H with a GTX 1650

| | |
|---|---|
| DeepDive itself, idle | 1.8 MB, 0 to 0.1% CPU; about 4 MB after work |
| The island, panel and pointer alone, moving | 1.4 to 2.8 MB, 0.5 to 1.9% CPU, 120 frames a second |
| DeepDive itself, working | 4 to 6 MB, 2.8% CPU |
| While it looks for a file, a few seconds | 4.6 MB, about 13% CPU |
| Speech helper, only while needed | about 120 MB with Whisper, the KittenTTS voice included; about 0.7 s from the end of a short request to its text |
| Speech helper, writing your words while you speak | 114 to 118 MB, about 12% CPU |
| Speech helper, waiting for its name in a quiet room | 116 MB, 0.0% CPU |
| Bundled model, while loaded | about 1 GB of graphics memory |

Memory is the private working set, the number Task Manager shows.

### Not tested yet

A person's voice (only computer voices so far, so accents are open), a real microphone and speakers; Ollama, LM Studio or OpenJarvis for real (only stand-ins);
more than one monitor; screen readers. How the KittenTTS voices sound to a person: Windows' speech recogniser understood Grace, Iris and
Martha word for word, or nearly, and Serena least.

### Working on it

`cargo test --workspace` in `app` runs the tests. To keep the program somewhere else, copy `deepdive.exe` and `deepdive-app.exe` from
`app\target\release` together with the folders `skills`, `models` and `runtime`.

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
It starts the model itself and stops it again when you choose Stop DeepDive (in the bar's menu, in Settings or in the icon's menu).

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

Listening is Whisper tiny.en by OpenAI (Apache-2.0), converted by the ONNX Community. The voices are KittenTTS 2 Nano by KittenML (Apache-2.0), run by Microsoft's ONNX Runtime (MIT). The word list and the rules for
pronouncing come from misaki by hexgrad (Apache-2.0), rewritten in Rust, with CMUdict and a small network by Peter Reid for other
words. The licences are in `voices/licences`.

The ideas of instant commands and a numbered control list are also used by Freefall (MIT), and one-pass scoring of a
short list by LocalDive (Apache-2.0). No code was copied from either.
