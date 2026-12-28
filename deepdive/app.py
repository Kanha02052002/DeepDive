"""The DeepDive window: a small panel that stays on top, with a tray icon and hold-to-talk.

The window runs on the main thread. Everything slow (reading the screen, the model, acting)
runs on one worker thread, and the two only talk through queues.
"""

from __future__ import annotations

import ctypes
import queue
import re
import subprocess
import threading
import time
import tkinter as tk
import urllib.request
from ctypes import wintypes
from pathlib import Path

from .agent import Agent, Watch
from .choose import LlamaServer
from .guide import frame
from .phrases import Phrases
from .runs import RunLog
from .screen import CREATE_NO_WINDOW, Screen, ScreenError
from .tray import Tray, talk_key_down
from .voice import Ear, VoiceError

ROOT = Path(__file__).resolve().parent.parent
URL = "http://127.0.0.1:9931"
INK, WELL, LINE = "#12201F", "#1B2D2B", "#2C4441"
TEXT, SOFT = "#E6EEEA", "#93A9A3"
MARK, GOOD = "#F26B3A", "#7CC4A4"
STATES = {"ready": SOFT, "listening": MARK, "working": GOOD, "asking": MARK}
MODES = {
    "preview": ("Preview", "Shows what it would do. Changes nothing."),
    "guide": ("Guide", "Points at the control and leaves it to you."),
    "live": ("Live", "Really does it. Move the mouse or press a key to stop."),
}
SURE_ENOUGH = 0.8  # below this, what was heard goes in the box for you to check
SHORTCUT = "Ctrl+Shift+Space"
READY = f"Hold {SHORTCUT} to talk, or tap it to type"

user32 = ctypes.WinDLL("user32")
user32.GetForegroundWindow.restype = wintypes.HWND
user32.SetForegroundWindow.argtypes = [wintypes.HWND]


class ModelServer:
    """Uses a model server that is already running, or starts one and stops it on quit."""

    def __init__(self) -> None:
        self.proc: subprocess.Popen | None = None

    def ready(self) -> bool:
        try:
            with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(URL + "/health", timeout=2) as r:
                return r.status == 200
        except OSError:
            return False

    def start(self) -> str:
        """An empty string once it answers, otherwise what is wrong."""
        if self.ready():
            return ""
        exe, model = ROOT / "runtime" / "llama-server.exe", ROOT / "models" / "Qwen3.5-0.8B-Q8_0.gguf"
        if not exe.exists() or not model.exists():
            return "The model files are missing; see README.md. Exact names still work."
        self.proc = subprocess.Popen(
            [str(exe), "-m", str(model), "--host", "127.0.0.1", "--port", "9931", "-ngl", "99", "-c", "8192", "-np", "4"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, creationflags=CREATE_NO_WINDOW,
        )  # fmt: skip
        for _ in range(120):
            if self.ready():
                return ""
            if self.proc.poll() is not None:
                break
            time.sleep(0.5)
        return "The model did not start. Exact names still work."

    def stop(self) -> None:
        if self.proc and self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait()


class Worker:
    """Does the slow work, one job at a time. `tell(kind, value)` reports back to the window."""

    def __init__(self, tell, *, screen=None, ear=None, model=None, server=None, watch=None, log=None, phrases=None, show=frame):
        self.tell = tell
        self.screen, self.ear = screen or Screen(), ear or Ear()
        self.server, self.watch = server or ModelServer(), watch or Watch(grace=0.8)
        self.show, self.apps = show, []
        self.agent = Agent(
            self.screen, model or LlamaServer(URL), ask=self._ask, say=lambda s: tell("say", s), stopped=self.watch.stopped,
            mouse=self.watch.mouse, phrases=phrases or Phrases(), log=log or RunLog(),
        )  # fmt: skip
        self._jobs: queue.Queue = queue.Queue()
        self._answer: queue.Queue = queue.Queue()
        self._thread = threading.Thread(target=self._loop, daemon=True)
        self._thread.start()

    tap = 0.25  # seconds; a shorter press is not talking

    def do(self, job: str, *args) -> None:
        self._jobs.put((job, args))

    def answer(self, yes: bool) -> None:
        self._answer.put(yes)

    def stop(self) -> None:
        self.watch.why = "you pressed Stop"
        self.watch._stop.set()

    def close(self) -> None:
        self.stop()
        self._jobs.put(("quit", ()))
        self._thread.join(8)

    def _ask(self, question: str) -> bool:
        while not self._answer.empty():
            self._answer.get()  # a click from an earlier question must not answer this one
        self.tell("ask", question.strip())
        while not self.watch.stopped():
            try:
                return self._answer.get(timeout=0.05)
            except queue.Empty:
                pass
        return False

    def _loop(self) -> None:
        while True:
            job, args = self._jobs.get()
            if job == "quit":
                break
            try:
                getattr(self, "_" + job)(*args)
            except (ScreenError, VoiceError, OSError) as e:
                self.tell("say", f"  failed: {e}")
            except Exception as e:  # the window must never be left waiting on a dead worker
                self.tell("say", f"  failed: unexpected problem: {type(e).__name__}: {e}")
            self.tell("idle", None)
        self.screen.close()
        self.ear.close()
        self.server.stop()

    def _begin(self) -> None:
        self.apps = [a["name"] for a in self.screen.apps()]
        self.ear.prepare([], self.apps)
        self.tell("note", "Starting the model...")
        self.tell("note", self.server.start())

    def _run(self, request: str, hwnd: int, mode: str) -> None:
        self.agent.live = mode == "live"
        self.agent.show = self.show if mode == "guide" else None
        self.agent.window = next((w for w in self.screen.windows() if w["hwnd"] == hwnd), None)
        ok = self.agent.run(request)
        if self.watch.stopped():
            self.tell("say", f"Stopped because {self.watch.why}.")
        self.tell("ran", ok)

    def _listen(self, hwnd: int, held) -> None:
        """Hear one request for as long as `held()` says the shortcut is down."""
        pressed = time.monotonic()
        while held():
            if time.monotonic() - pressed >= self.tap:
                break
            time.sleep(0.01)
        else:
            if self.tap:
                self.tell("tap", None)  # a quick press opens the bar for typing; the microphone stays shut
                return
        self.ear.start()
        self.tell("listening", None)
        end = time.monotonic() + 20
        while held() and time.monotonic() < end and not self.watch.stopped():
            time.sleep(0.02)
        self.tell("heard", self.ear.stop())

    def _learn(self, hwnd: int) -> None:
        """Teach the recogniser the names in the window in use."""
        names = [i["phrase"] for i in self.agent.phrases.items]
        try:
            names += [e.label for e in self.screen.snapshot(hwnd).elements if e.label]
        except ScreenError:
            return
        self.ear.prepare(names, self.apps)


class Panel:
    def __init__(self, root: tk.Tk, make_worker=Worker, tray: bool = True) -> None:
        self.root, self.news = root, queue.Queue()
        self.z = root.winfo_fpixels("1i") / 96
        self.mode, self.busy, self.target, self.target_name = "preview", False, 0, ""
        self.question = ""
        self._build()
        self.worker = make_worker(lambda kind, value: self.news.put((kind, value)))
        self.tray = Tray(lambda what: self.news.put((what, None)), STATES) if tray else None
        self.set_mode("preview")
        self.set_state("ready")
        if self.tray and not self.tray.shortcut_ok:
            self.note.config(text=f"{SHORTCUT} is taken by another program, so talking is off.")
        self.busy = True
        self.worker.do("begin")
        self._later = {}
        self._soon(30, self._read_news)
        self._soon(300, self._follow)

    # ---- layout: a bar at the bottom of the screen; the story and questions open above it

    def px(self, n: float) -> int:
        return round(n * self.z)

    def _build(self) -> None:
        r, px = self.root, self.px
        r.title("DeepDive")
        r.configure(bg=INK)
        r.overrideredirect(True)
        r.attributes("-topmost", True)
        body, small = ("Segoe UI Variable Text", 10), ("Segoe UI Variable Text", 9)
        self.width = px(580)
        inner = self.width - 2 * px(18)

        self.above = tk.Frame(r, bg=INK)
        self.story = tk.Text(self.above, bg=INK, fg=TEXT, font=body, bd=0, height=2, width=10, wrap="word", highlightthickness=0,
                             padx=0, pady=0, spacing3=px(3), cursor="arrow", state="disabled")  # fmt: skip
        self.story.pack(fill="x", padx=px(18), pady=(px(12), px(10)))
        self.story.tag_config("step", foreground=TEXT, font=("Segoe UI Variable Text", 10, "bold"), spacing1=px(4))
        self.story.tag_config("detail", foreground=SOFT)
        self.story.tag_config("bad", foreground=MARK)
        self.card = tk.Frame(self.above, bg=WELL)
        self.no = self._button(self.card, "Don't", lambda: self.reply(False), body, bg=LINE)
        self.no.pack(side="right", padx=(px(8), px(12)), pady=px(10))
        self.yes = self._button(self.card, "Go ahead", lambda: self.reply(True), body, bg=MARK, fg=INK)
        self.yes.pack(side="right", pady=px(10))
        self.ask_text = tk.Label(self.card, bg=WELL, fg=TEXT, font=body, justify="left", anchor="w", wraplength=inner - px(220))
        self.ask_text.pack(side="left", fill="x", expand=True, padx=px(12), pady=px(10))
        self.rule = tk.Frame(self.above, bg=LINE, height=1)
        self.rule.pack(side="bottom", fill="x")

        self.bar = tk.Frame(r, bg=INK)
        self.bar.pack(side="bottom", fill="x", padx=px(18), pady=(px(12), px(10)))
        row = tk.Frame(self.bar, bg=INK)
        row.pack(fill="x")
        # The same three depth lines as the tray icon; their colour is the state.
        self.mark = tk.Canvas(row, width=px(26), height=px(24), bg=INK, highlightthickness=0, cursor="fleur")
        for i, half in enumerate((12, 8, 4)):
            self.mark.create_rectangle(px(13 - half), px(3 + 7 * i), px(13 + half), px(7 + 7 * i), width=0, fill=SOFT)
        self.mark.pack(side="left", padx=(0, px(12)))
        self._button(row, "Hide", self.hide, small, fg=SOFT).pack(side="right", padx=(px(4), 0))
        self.go = self._button(row, "Run", self.go_or_stop, body, bg=LINE)
        self.go.config(width=5)
        self.go.pack(side="right", padx=(px(10), 0))
        self.box = tk.Entry(row, bg=INK, fg=TEXT, insertbackground=TEXT, font=("Segoe UI Variable Display", 13), bd=0, highlightthickness=0)
        self.box.pack(side="left", fill="x", expand=True)
        self.box.bind("<Return>", lambda e: self.submit())
        self.hint = tk.Label(self.box, text="What should I do?", bg=INK, fg=SOFT, font=("Segoe UI Variable Display", 13), cursor="xterm")
        self.hint.bind("<Button-1>", lambda e: self.box.focus_force())
        self.box.bind("<KeyRelease>", lambda e: self._hint())

        under = tk.Frame(self.bar, bg=INK)
        under.pack(fill="x", pady=(px(10), 0))
        self.mode_buttons = {}
        for key, (name, _) in MODES.items():
            b = self._button(under, name, lambda k=key: self.set_mode(k), small)
            b.config(padx=px(9), pady=px(1))
            b.pack(side="left", padx=(0, px(4)))
            self.mode_buttons[key] = b
        self.where = tk.Label(under, text="", bg=INK, fg=SOFT, font=small, anchor="e")
        self.where.pack(side="right")
        self.note = tk.Label(self.bar, text=READY, bg=INK, fg=SOFT, font=small, anchor="w")
        self.note.pack(fill="x", pady=(px(6), 0))

        r.bind("<Escape>", lambda e: self.hide())
        self.mark.bind("<Button-1>", lambda e: setattr(self, "_grab", (e.x_root - self.x, e.y_root - self.bottom)))
        self.mark.bind("<B1-Motion>", lambda e: self._move(e.x_root - self._grab[0], e.y_root - self._grab[1]))
        area = wintypes.RECT()
        user32.SystemParametersInfoW(0x30, 0, ctypes.byref(area), 0)  # the screen without the taskbar
        self._move((area.left + area.right - self.width) // 2, area.bottom - px(20))
        self._hint()
        round_corners = ctypes.c_int(2)
        ctypes.WinDLL("dwmapi").DwmSetWindowAttribute(user32.GetParent(r.winfo_id()), 33, ctypes.byref(round_corners), 4)

    def _button(self, parent, text, command, font, bg=INK, fg=TEXT) -> tk.Button:
        return tk.Button(parent, text=text, command=command, font=font, bg=bg, fg=fg, activebackground=bg, activeforeground=fg,
                         bd=0, relief="flat", cursor="hand2", padx=self.px(12), pady=self.px(3))  # fmt: skip

    def _move(self, x: int, bottom: int) -> None:
        self.x, self.bottom = x, bottom
        self._fit()

    def _fit(self) -> None:
        """As tall as what is showing, growing upward from where the bar sits."""
        if self.above.winfo_manager():
            self.root.update_idletasks()
            lines = self.story.count("1.0", "end-1c", "displaylines")
            lines = (lines[0] if isinstance(lines, tuple) else lines) or 0
            self.story.config(height=max(1, min(lines + 1, 9)))
        self.root.update_idletasks()
        height = self.root.winfo_reqheight()
        self.root.geometry(f"{self.width}x{height}+{self.x}+{self.bottom - height}")

    def _hint(self) -> None:
        self.hint.place_forget() if self.box.get() else self.hint.place(x=self.px(2), rely=0.5, anchor="w")

    def _fill(self, words: str) -> None:
        self.box.delete(0, "end")
        self.box.insert(0, words)
        self._hint()

    # ---- what the person does

    def set_mode(self, mode: str) -> None:
        self.mode = mode
        for key, b in self.mode_buttons.items():
            on = key == mode
            back = (MARK if key == "live" else SOFT) if on else INK
            b.config(bg=back, fg=INK if on else SOFT, activebackground=back, activeforeground=INK if on else TEXT)
        self.note.config(text=MODES[mode][1])

    def go_or_stop(self) -> None:
        self.worker.stop() if self.busy else self.submit()

    def submit(self) -> None:
        request = self.box.get().strip()
        if request and not self.busy:
            self._fill("")
            self.start(request)

    def start(self, request: str) -> None:
        self.story.config(state="normal")
        self.story.delete("1.0", "end")
        self.story.config(state="disabled")
        self.above.pack(side="top", fill="x")
        self._busy(True)
        self._step_aside()
        self.worker.watch.begin()  # here, not on the worker: a Stop pressed right after this must count
        self.worker.do("run", request, self.target, self.mode)

    def _step_aside(self) -> None:
        """Hand the keyboard back to the window being worked in; only the front program may do that."""
        if self.mode == "live" and self.target and self._ours(user32.GetForegroundWindow()):
            user32.AllowSetForegroundWindow(-1)
            user32.SetForegroundWindow(self.target)

    def reply(self, yes: bool) -> None:
        if self.question:
            self.question = ""
            self.card.pack_forget()
            self._fit()
            self.set_state("working")
            self._step_aside()
            self.worker.answer(yes)

    def talk(self, held=talk_key_down) -> None:
        self.show(focus=False)
        if self.busy:
            self.note.config(text="Still working. Press Stop first.")
            return
        self._busy(True)
        self.worker.watch.begin()
        self.worker.do("listen", self.target, held)

    def hide(self) -> None:
        self.root.withdraw()

    def show(self, focus: bool = True) -> None:
        before = user32.GetForegroundWindow()
        self.root.deiconify()
        self.root.attributes("-topmost", True)
        if focus:
            self.root.focus_force()
            self.box.focus_set()
        else:
            # Keys being typed elsewhere must keep going there, not into the bar.
            self.root.update_idletasks()
            if before and not self._ours(before) and self._ours(user32.GetForegroundWindow()):
                user32.SetForegroundWindow(before)

    def _soon(self, ms: int, what) -> None:
        self._later[what.__name__] = self.root.after(ms, what)

    def quit(self) -> None:
        for job in self._later.values():
            self.root.after_cancel(job)
        if self.tray:
            self.tray.close()
        self.worker.close()
        self.root.destroy()

    # ---- what the worker reports

    def set_state(self, state: str) -> None:
        self.mark.itemconfig("all", fill=STATES[state])
        if self.tray:
            self.tray.state(state)

    def _busy(self, busy: bool) -> None:
        self.busy = busy
        self.go.config(text="Stop" if busy else "Run", bg=MARK if busy else LINE, fg=INK if busy else TEXT)
        self.set_state("working" if busy else "ready")

    def _say(self, line: str) -> None:
        text = line.strip()
        bad = text.startswith(("failed", "refused", "not done", "Stopped"))
        tag = "bad" if bad else "detail" if line.startswith("  ") else "step"
        if tag == "step" and text.startswith("[") and "] " in text:
            text = text.split("] ", 1)[1]
        text = re.sub(r" \[(\w+), (\d+%), \d+ ms\]$", lambda m: f" ({m[2]} sure)" if m[1] == "model" else "", text)
        text = text[:1].upper() + text[1:]
        self.story.config(state="normal")
        self.story.insert("end", text + "\n", tag)
        self.story.config(state="disabled")
        self._fit()
        self.story.see("end")

    def _read_news(self) -> None:
        while True:
            try:
                kind, value = self.news.get_nowait()
            except queue.Empty:
                break
            if kind == "quit":
                return self.quit()
            self._news(kind, value)
        self._soon(30, self._read_news)

    def _news(self, kind: str, value) -> None:
        if kind == "say":
            self._say(value)
        elif kind == "note":
            self.note.config(text=value or READY)
        elif kind == "ask":
            self.question = value
            self.ask_text.config(text=value[:1].upper() + value[1:])
            self.above.pack(side="top", fill="x")
            self.card.pack(fill="x", padx=self.px(18), pady=(0, self.px(12)))
            self._fit()
            self.set_state("asking")
            self.show(focus=False)
        elif kind == "listening":
            self.set_state("listening")
            self.note.config(text="Listening. Let go when you have finished.")
        elif kind == "tap":
            self.show()
        elif kind == "heard":
            self._heard = value
        elif kind == "idle":
            self.question = ""
            self.card.pack_forget()
            self._fit()
            self._busy(False)
            if self.note.cget("text").startswith("Listening"):
                self.note.config(text=READY)
            heard, self._heard = getattr(self, "_heard", None), None
            if heard and not self.worker.watch.stopped():
                words, sure = heard
                if sure >= SURE_ENOUGH:
                    self.start(words)
                else:
                    self._fill(words)
                    self.note.config(text="Not sure I heard that right. Fix it if needed, then press Run.")
        elif kind == "show":
            self.show() if self.root.state() == "withdrawn" else self.hide()
        elif kind == "talk":
            self.talk()

    def _ours(self, hwnd) -> bool:
        pid = wintypes.DWORD()
        user32.GetWindowThreadProcessId(wintypes.HWND(hwnd), ctypes.byref(pid))
        return pid.value == ctypes.WinDLL("kernel32").GetCurrentProcessId()

    def _follow(self) -> None:
        """Work in whichever window the person used last, other than this one."""
        hwnd = user32.GetForegroundWindow()
        if hwnd and hwnd != self.target and not self._ours(hwnd):
            title, cls = ctypes.create_unicode_buffer(200), ctypes.create_unicode_buffer(100)
            user32.GetWindowTextW(wintypes.HWND(hwnd), title, 200)
            user32.GetClassNameW(wintypes.HWND(hwnd), cls, 100)
            if title.value and cls.value not in ("Progman", "WorkerW", "Shell_TrayWnd", "XamlExplorerHostIslandWindow"):
                self.target = hwnd
                self.where.config(text="Working in " + (title.value if len(title.value) < 40 else title.value[:38] + "..."))
                if not self.busy:
                    self.worker.do("learn", hwnd)
        self._soon(300, self._follow)


def main() -> int:
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.CreateMutexW(None, False, "DeepDiveApp")
    if ctypes.get_last_error() == 183:
        print("DeepDive is already open; look for its icon near the clock.")
        return 1
    ctypes.WinDLL("shcore").SetProcessDpiAwareness(1)
    root = tk.Tk()
    Panel(root)
    root.mainloop()
    return 0
