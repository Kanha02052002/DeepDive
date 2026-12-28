"""Runs the steps: look, choose, check, act, look again."""

from __future__ import annotations

import ctypes
import ctypes.wintypes
import threading
import time
from collections import deque
from difflib import SequenceMatcher

from . import safety
from .choose import MIN_CONFIDENCE, ModelError, choose, describe
from .keyboard import RealKeys
from .screen import Screen, ScreenError
from .steps import Step, parse, split


_PRESS = {"left": "press", "right": "right-click", "double": "double-click"}
BROWSERS = {"chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "arc", "zen", "librewolf", "chromium"}


class Watch:
    """Stops a run when Esc is pressed twice within a second, or when the person moves the mouse or types."""

    MOVED = 25  # pixels; a nudge of the desk is not a takeover

    def __init__(self, grace: float = 0) -> None:
        self._grace, self._since = grace, 0.0
        self._keys: RealKeys | None = None
        self._user32 = ctypes.WinDLL("user32")
        self._stop = threading.Event()
        self._home: tuple[int, int] | None = None  # where the pointer should stay; None: not watching it
        self.why = ""
        threading.Thread(target=self._loop, daemon=True).start()

    def stopped(self) -> bool:
        return self._stop.is_set()

    def begin(self) -> None:
        self._stop.clear()
        self.why = ""

    def _where(self) -> tuple[int, int]:
        p = ctypes.wintypes.POINT()
        self._user32.GetCursorPos(ctypes.byref(p))
        return p.x, p.y

    def mouse(self, watch: bool) -> None:
        """Off while DeepDive moves the pointer itself, or while the person is answering a question."""
        self._since = time.monotonic()
        self._home = self._where() if watch else None
        if watch and not self._keys:
            self._keys = RealKeys(self._typed)
        elif not watch and self._keys:
            self._keys.close()
            self._keys = None

    def _typed(self) -> None:
        if time.monotonic() - self._since >= self._grace:
            self.why = self.why or "you pressed a key"
            self._stop.set()

    def _loop(self) -> None:
        down, last = False, -10.0
        while True:
            now_down = bool(self._user32.GetAsyncKeyState(0x1B) & 0x8000)
            if now_down and not down:
                if time.monotonic() - last < 1:
                    self.why = "you pressed Esc twice"
                    self._stop.set()
                last = time.monotonic()
            down = now_down
            home = self._home
            if home:
                x, y = self._where()
                if time.monotonic() - self._since < self._grace:
                    if home is self._home:
                        self._home = (x, y)
                    time.sleep(0.02)
                    continue
                if home is self._home and max(abs(x - home[0]), abs(y - home[1])) > self.MOVED:
                    self.why = "you moved the mouse"
                    self._stop.set()
            time.sleep(0.02)


class Agent:
    def __init__(
        self, screen: Screen, model, *, live=False, ask=lambda q: False, say=print,
        stopped=lambda: False, mouse=lambda on: None, phrases=None, log=lambda row: None, show=None,
    ):  # fmt: skip
        self.screen, self.model, self.live = screen, model, live
        self.ask, self.say, self.stopped, self.mouse = ask, say, stopped, mouse
        self.phrases, self.log, self.show = phrases, log, show
        self.window: dict | None = None
        self._typed_in: tuple | None = None  # where the last step typed
        self._scrolled: tuple[float, int] | None = None  # when, how far
        self._row: dict = {}  # timings of the current step

    def pick_window(self, title: str = "", exclude: int = 0) -> None:
        wins = [w for w in self.screen.windows() if w["hwnd"] != exclude and title.lower() in w["title"].lower()]
        self.window = wins[0] if wins else None

    def _app(self) -> str:
        return self.window["app"] if self.window else ""

    def run(self, request: str) -> bool:
        """True when every step ran (or, in a preview, could be worked out)."""
        todo = deque((s, False) for s in split(request))
        n = 0
        self.mouse(self.live)
        try:
            while todo:
                raw, taught = todo.popleft()
                if self.stopped():
                    self.say("Stopped.")
                    return False
                # A taught phrase is swapped once, never again inside itself.
                if not taught and self.phrases and (meaning := self.phrases.meaning(raw, self._app())):
                    self.say(f'"{raw}" means: {meaning}')
                    todo.extendleft((s, True) for s in reversed(split(meaning)))
                    continue
                n += 1
                step = parse(raw)
                if step.browser and self._app().lower() not in BROWSERS:
                    step = Step("press", raw, target=raw)
                self.say(f"[{n}/{n + len(todo)}] {raw}")
                self._row = {"kind": step.kind, "app": self._app(), "live": self.live}
                try:
                    ok = self._step(step)
                except (ScreenError, ModelError) as e:
                    self.say(f"  failed: {e}")
                    self._row["error"] = str(e)[:200]
                    ok = False
                self.log({**self._row, "result": "ok" if ok else "stopped"})
                if not ok:
                    return False
                if not self.live and step.kind not in ("scroll", "again", "wait") and todo:
                    self.say("  preview ends here: later steps depend on what this one changes")
                    return True
            return True
        finally:
            self.mouse(False)

    def _permitted(self, step: Step, el, what: str, unsure: str = "") -> bool:
        verdict, reason = safety.check(step, el, self.window["app"] if self.window else "")
        if verdict == "deny":
            self.say(f"  refused: {what}: {reason}")
            return False
        reason = "; ".join(r for r in (reason if verdict == "ask" else "", unsure) if r)
        if not self.live:
            self.say(f"  would {'ask, then ' if reason else ''}{what}" + (f" ({reason})" if reason else ""))
            return True
        if reason:
            self.mouse(False)
            yes = self.ask(f"  {what}? ({reason})")
            self.mouse(True)
            if not yes:
                self.say("  not done: you did not approve it")
                return False
        if self.stopped():
            self.say("Stopped.")
            return False
        return True

    def _step(self, step: Step) -> bool:
        if step.kind == "open":
            return self._open(step)
        if step.kind == "switch":
            return self._switch(step)
        if step.kind == "wait":
            self.say(f"  {'waiting' if self.live else 'would wait'} {step.seconds:g} s")
            end = time.monotonic() + (step.seconds if self.live else 0)
            while time.monotonic() < end and not self.stopped():
                time.sleep(0.05)
            return True
        if step.kind == "again":
            if not self._scrolled or time.monotonic() - self._scrolled[0] > 15:
                self.say("  failed: there was no scroll just now to repeat")
                return False
            far = self._scrolled[1] * step.scale
            step = Step("scroll", step.raw, notches=int(far) or (1 if far > 0 else -1))
        if self.window is None:
            self.say("  failed: no window to work in")
            return False
        if step.kind in ("scroll", "keys"):
            what = f"press {step.target}" if step.kind == "keys" else step.raw
            if self._permitted(step, None, what) and self.live:
                hwnd = self.window["hwnd"]
                self._typed_in = None
                if step.kind == "keys":
                    self.screen.keys(hwnd, step.keys)
                else:
                    self.mouse(False)
                    self.screen.scroll(hwnd, step.notches)
                    self.mouse(True)
                    self._scrolled = (time.monotonic(), step.notches)
                self.say("  done")
                return True
            return not self.live
        try:
            return self._use_control(step)
        except ScreenError as e:
            # Nothing was done yet: the control moved or changed after it was chosen.
            if str(e) != "stale_target":
                raise
            self.say("  the screen changed; looking again")
            return self._use_control(step)

    def _settled(self, hwnd: int, wait: float = 2.0):
        """The screen once two looks in a row agree, so a loading window is not read half-drawn."""
        end = time.monotonic() + wait
        last = self.screen.snapshot(hwnd)
        while time.monotonic() < end:
            time.sleep(0.1)
            now = self.screen.snapshot(hwnd)
            if now.elements and now.signature() == last.signature():
                return now
            last = now
        return last

    def _use_control(self, step: Step) -> bool:
        hwnd = self.window["hwnd"]
        started = time.perf_counter()
        before = self._settled(hwnd)
        self._row["look_ms"] = round((time.perf_counter() - started) * 1000)
        started = time.perf_counter()
        pick = choose(step, before.title, before.elements, self.model)
        ms = (time.perf_counter() - started) * 1000
        if pick.element is None:
            self.say("  failed: nothing on screen matches")
            return False
        el = pick.element
        self._row |= {"control": describe(el), "how": pick.how, "confidence": round(pick.confidence, 3), "choose_ms": round(ms)}
        self.say(f"  chose {describe(el)} [{pick.how}, {pick.confidence:.0%}, {ms:.0f} ms]")
        what = f'type "{step.text}" into {describe(el)}' if step.kind == "type" else f"{_PRESS[step.click]} {describe(el)}"
        if self.show:
            self.show(el, what)
        doubts = [] if pick.confidence >= MIN_CONFIDENCE else [f"only {pick.confidence:.0%} sure"]
        # Apps such as Notepad reopen old notes: never add to someone's text unasked.
        place = (hwnd, el.role, el.name, el.autoid)
        if step.kind == "type" and el.filled and place != self._typed_in:
            doubts.append("it already has text, and this adds to it")
        unsure = "; ".join(doubts)
        if not self._permitted(step, el, what, unsure):
            return False
        if not self.live:
            return True
        old = {w["hwnd"] for w in self.screen.windows()}
        started = time.perf_counter()
        self.mouse(False)  # some controls can only be used with the pointer
        if step.kind == "type":
            self.screen.type(hwnd, el, step.text)
            self._typed_in = place
        elif step.click != "left":
            self._typed_in = None
            self.screen.click(hwnd, el, right=step.click == "right", count=2 if step.click == "double" else 1)
        else:
            self._typed_in = None
            try:
                self.screen.press(hwnd, el)
            except ScreenError as e:
                # Some apps do not answer until the dialog they opened is closed.
                if str(e) != "timeout":
                    raise
        self.mouse(True)
        self._row["act_ms"] = round((time.perf_counter() - started) * 1000)
        started = time.perf_counter()
        changed = self._changed(hwnd, before)
        self._row["seen_ms"] = round((time.perf_counter() - started) * 1000)
        # A click can open another window of the same app; the next step means that one.
        # Dialogs belong to the window (owner) and are already read as part of it.
        opened = [
            w for w in self.screen.windows()
            if w["hwnd"] not in old and w["pid"] == self.window["pid"] and w["owner"] != hwnd
        ]  # fmt: skip
        if opened:
            self.window = opened[0]
            self.say(f'  now in "{self.window["title"]}"')
            changed = True
        self.say("  done" if changed else "  done, but nothing visible changed")
        return True

    def _changed(self, hwnd: int, before, wait: float = 1.5) -> bool:
        end = time.monotonic() + wait
        while True:
            try:
                if self.screen.snapshot(hwnd).signature() != before.signature():
                    return True
            except ScreenError as e:
                if str(e) == "window_gone":
                    return True
                raise
            if time.monotonic() > end:
                return False
            time.sleep(0.1)

    def _switch(self, step: Step) -> bool:
        want = step.target.lower()
        wins = [w for w in self.screen.windows() if want in f'{w["title"]} {w["app"]}'.lower()]
        if not wins:
            self.say(f'  failed: no open window matches "{step.target}"')
            return False
        self.say(f'  {"now" if self.live else "would switch to"} "{wins[0]["title"]}"')
        if self.live:
            self.screen.activate(wins[0]["hwnd"])
        self.window = wins[0]
        return True

    def _open(self, step: Step) -> bool:
        want = step.target.lower()

        def score(app: dict) -> float:
            name = app["name"].lower()
            return 2.0 if name == want else SequenceMatcher(None, want, name).ratio() + 0.5 * (want in name.split())

        app = max(self.screen.apps(), key=score, default=None)
        if app is None or score(app) < 0.7:
            self.say(f'  failed: no installed app called "{step.target}"')
            return False
        # Check the app that will really open, not only the words used for it.
        found = Step("open", step.raw, target=app["name"])
        unsure = "" if score(app) >= 1 else "the name is only a near match"
        if not self._permitted(found, None, f'open "{app["name"]}"', unsure):
            return False
        if not self.live:
            return True
        old = {w["hwnd"] for w in self.screen.windows()}
        self.screen.launch(app["id"])
        end = time.monotonic() + 10
        while time.monotonic() < end and not self.stopped():
            new = [w for w in self.screen.windows() if w["hwnd"] not in old]
            if new:
                self.window = new[0]
                self.say(f'  opened "{app["name"]}"')
                return True
            time.sleep(0.2)
        # Already running: some apps only come to the front.
        front = self.screen.front()
        self.window = next((w for w in self.screen.windows() if w["hwnd"] == front and want in w["title"].lower()), None)
        self.say("  switched to its open window" if self.window else "  failed: no window appeared")
        return self.window is not None
