from __future__ import annotations

import argparse
import sys

from .agent import Agent, Watch
from .choose import LlamaServer, ModelError
from .guide import frame
from .phrases import Phrases
from .runs import RunLog, replay
from .screen import Screen, ScreenError
from .voice import VoiceError, listen, recognizers, speak

HELP = """other commands:
  app                                   open the DeepDive window
  doctor                                check that everything needed is in place
  replay                                timings of the last run
  teach "PHRASE" "REQUEST" [--app APP]  use your own words for a request
  forget "PHRASE" [--app APP]           undo that
  phrases                               list what you taught
  mcp [--live]                          let other AI agents use DeepDive (MCP over stdio)
"""


def ask(question: str) -> bool:
    if not sys.stdin.isatty():
        return False
    return input(question + " [y/N] ").strip().lower() in ("y", "yes")


def talk(agent: Agent, screen: Screen, run) -> int:
    """Hear a request, show it, and run it only once the person agrees with the words."""
    apps = [x["name"] for x in screen.apps()]
    while True:
        if input("\nPress Enter and speak, or q to quit: ").strip().lower() == "q":
            return 0
        names = [i["phrase"] for i in agent.phrases.items]
        if agent.window:
            try:
                names += [e.label for e in screen.snapshot(agent.window["hwnd"]).elements if e.label]
            except ScreenError:
                agent.window = None
        print("Listening...")
        try:
            heard, sure = listen(names, apps)
        except VoiceError as e:
            print(f"  {e}")
            continue
        fix = input(f'Heard "{heard}" ({sure:.0%} sure). Enter to go on, n to drop it, or type it correctly: ').strip()
        if fix.lower() != "n":
            run(fix or heard)


def doctor(server: str) -> int:
    screen, bad = Screen(), 0

    def line(name: str, check) -> None:
        nonlocal bad
        try:
            print(f"  ok       {name}: {check()}")
        except (ScreenError, ModelError, VoiceError) as e:
            bad += 1
            print(f"  MISSING  {name}: {e}")

    def model() -> str:
        LlamaServer(server, timeout=10).fits("Is water wet?")
        return f"answering at {server}"

    try:
        line("reading the screen", lambda: f"{len(screen.windows())} windows open")
        line("local model (start_model.ps1)", model)
        line("speech recognition", recognizers)
    finally:
        screen.close()
    return 1 if bad else 0


def extra(argv: list[str]) -> int | None:
    """The commands that are not requests; None when this is a request."""
    name = argv[0] if argv else ""
    if name not in ("app", "doctor", "replay", "teach", "forget", "phrases", "mcp"):
        return None
    p = argparse.ArgumentParser(prog=f"deepdive {name}")
    if name in ("teach", "forget"):
        p.add_argument("phrase")
        p.add_argument("--app", default="", help="only while this app is in use, for example Notepad")
    if name == "teach":
        p.add_argument("request")
    if name in ("doctor", "mcp"):
        p.add_argument("--server", default="http://127.0.0.1:9931")
    if name == "mcp":
        p.add_argument("--live", action="store_true", help="also allow acting; risky steps are still refused")
    a = p.parse_args(argv[1:])
    if name == "app":
        from .app import main as app

        return app()
    if name == "doctor":
        return doctor(a.server)
    if name == "replay":
        print(replay())
    elif name == "teach":
        Phrases().teach(a.phrase, a.request, a.app)
        print(f'"{a.phrase}" now means: {a.request}' + (f" (in {a.app})" if a.app else ""))
    elif name == "forget":
        print("Forgotten." if Phrases().forget(a.phrase, a.app) else "There was no such phrase.")
    elif name == "phrases":
        for i in Phrases().items:
            print(f'"{i["phrase"]}" -> {i["request"]}' + (f' (in {i["app"]})' if i["app"] else ""))
    else:
        from .mcp_server import serve

        screen = Screen()
        try:
            serve(screen, LlamaServer(a.server), a.live)
        finally:
            screen.close()
    return 0


def main() -> int:
    sys.stdout.reconfigure(errors="replace")
    if (code := extra(sys.argv[1:])) is not None:
        return code
    p = argparse.ArgumentParser(
        prog="deepdive", description="Drive Windows apps with a small local model.",
        epilog=HELP, formatter_class=argparse.RawDescriptionHelpFormatter,
    )  # fmt: skip
    p.add_argument("request", nargs="?", help='for example: "open notepad then type \'hello\'"')
    p.add_argument("--voice", action="store_true", help="speak requests instead of typing them")
    p.add_argument("--speak", action="store_true", help="read the outcome aloud")
    how = p.add_mutually_exclusive_group()
    how.add_argument("--live", action="store_true", help="really do it; without this, only a preview is shown")
    how.add_argument("--guide", action="store_true", help="point at the control on screen, and leave it to you")
    p.add_argument("--window", default="", help="work in the window whose title contains this")
    p.add_argument("--server", default="http://127.0.0.1:9931", help="local llama-server address")
    a = p.parse_args()
    if not a.request and not a.voice:
        p.error("give a request, or use --voice")
    screen, watch, said = Screen(), Watch(), [""]

    def say(line: str) -> None:
        said[0] = line.strip()
        print(line)

    def run(request: str) -> bool:
        watch.begin()
        ok = agent.run(request)
        if watch.stopped():
            say(f"Stopped because {watch.why}.")
        if a.speak:
            speak(said[0])
        return ok

    try:
        agent = Agent(
            screen, LlamaServer(a.server), live=a.live, ask=ask, say=say, stopped=watch.stopped, mouse=watch.mouse,
            phrases=Phrases(), log=RunLog(), show=frame if a.guide else None,
        )  # fmt: skip
        # The window in front now is the terminal this was typed in.
        agent.pick_window(a.window, exclude=0 if a.window else screen.front())
        if agent.window:
            print(f'Window: {agent.window["title"]}')
        elif a.window:
            print(f'No window title contains "{a.window}".')
            return 1
        if a.live:
            print("Press Esc twice or move the mouse to stop.")
        if a.voice:
            return talk(agent, screen, run)
        return 0 if run(a.request) else 1
    finally:
        screen.close()


if __name__ == "__main__":
    sys.exit(main())
