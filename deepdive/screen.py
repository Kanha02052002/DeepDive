"""Reads and drives Windows through the PowerShell helper (uia_host.ps1)."""

from __future__ import annotations

import json
import queue
import re
import subprocess
import threading
from collections import deque
from dataclasses import dataclass
from pathlib import Path

HOST = Path(__file__).with_name("uia_host.ps1")
CREATE_NO_WINDOW = 0x08000000
_SHORTCUT = re.compile(r"\s*\((?:(?:ctrl|alt|shift|win)\+)+[^)]*\)$", re.I)  # "Bold (Ctrl+B)" -> "Bold"


class ScreenError(RuntimeError):
    """The helper refused or failed; str(e) is a short code or message."""


@dataclass(frozen=True)
class Element:
    id: int
    role: str
    name: str
    autoid: str = ""
    help: str = ""
    value: str = ""
    state: str = ""
    password: bool = False
    focused: bool = False
    dialog: bool = False
    filled: bool = False  # already holds text
    rect: tuple = (0, 0, 0, 0)

    @property
    def label(self) -> str:
        """What a person would call it; icon buttons often only have an id."""
        name = " ".join((self.name or self.help or self.autoid).split())
        return (_SHORTCUT.sub("", name) or name)[:60]

    @property
    def takes_text(self) -> bool:
        return self.role in ("field", "document", "combobox")


@dataclass(frozen=True)
class Snapshot:
    title: str
    elements: tuple[Element, ...]

    def signature(self) -> tuple:
        return (self.title, tuple((e.role, e.name, e.value, e.state, e.focused, e.filled) for e in self.elements))


class Helper:
    """A long-running PowerShell script that answers one JSON line with another."""

    script: Path

    def __init__(self) -> None:
        self._proc: subprocess.Popen | None = None
        self._replies: queue.Queue = queue.Queue()
        self._n = 0
        self._errors: deque[str] = deque(maxlen=20)

    def _start(self) -> None:
        self._replies = replies = queue.Queue()
        self._proc = proc = subprocess.Popen(
            ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", str(self.script)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            creationflags=CREATE_NO_WINDOW,
        )

        def pump() -> None:
            for line in proc.stdout:
                replies.put(line)
            replies.put(None)

        def errors() -> None:
            for line in proc.stderr:
                self._errors.append(line.strip())

        self._errors.clear()
        threading.Thread(target=pump, daemon=True).start()
        threading.Thread(target=errors, daemon=True).start()

    def call(self, op: str, timeout: float = 15, **args) -> dict:
        if self._proc is None or self._proc.poll() is not None:
            self._start()
            timeout += 15  # first call also compiles the helper
        self._n += 1
        # ASCII JSON, so the console input code page cannot damage the text.
        self._proc.stdin.write(json.dumps({"n": self._n, "op": op, **args}) + "\n")
        self._proc.stdin.flush()
        try:
            line = self._replies.get(timeout=timeout)
        except queue.Empty:
            self.close()  # a stuck app can block UI Automation; start clean next time
            raise ScreenError("timeout") from None
        if line is None:
            raise ScreenError("a helper stopped: " + " ".join(self._errors)[:400])
        reply = json.loads(line)
        if not reply.get("ok"):
            raise ScreenError(reply.get("error") or "failed")
        return reply

    def close(self) -> None:
        if self._proc is not None:
            self._proc.kill()
            self._proc.wait()
            self._proc.stdin.close()
            self._proc.stdout.close()
            self._proc.stderr.close()
            self._proc = None


class Screen(Helper):
    script = HOST

    def front(self) -> int:
        return self.call("front")["hwnd"]

    def windows(self) -> list[dict]:
        return self.call("windows")["windows"]

    def snapshot(self, hwnd: int) -> Snapshot:
        r = self.call("snapshot", hwnd=hwnd)
        return Snapshot(r["title"], tuple(Element(**{**e, "rect": tuple(e["rect"])}) for e in r["elements"]))

    def press(self, hwnd: int, el: Element) -> str:
        return self.call("press", hwnd=hwnd, id=el.id, name=el.name, role=el.role)["via"]

    def type(self, hwnd: int, el: Element, text: str) -> str:
        return self.call("type", hwnd=hwnd, id=el.id, name=el.name, role=el.role, text=text)["via"]

    def click(self, hwnd: int, el: Element, *, right: bool = False, count: int = 1) -> None:
        self.call("click", hwnd=hwnd, id=el.id, name=el.name, role=el.role, right=right, count=count)

    def activate(self, hwnd: int) -> None:
        self.call("activate", hwnd=hwnd)

    def keys(self, hwnd: int, keys: str) -> None:
        self.call("keys", hwnd=hwnd, keys=keys)

    def scroll(self, hwnd: int, notches: int) -> None:
        self.call("scroll", hwnd=hwnd, notches=notches)

    def apps(self) -> list[dict]:
        return self.call("apps", timeout=30)["apps"]

    def launch(self, app_id: str) -> None:
        self.call("launch", id=app_id)
