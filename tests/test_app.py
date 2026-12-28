"""The DeepDive window with a pretend screen and microphone. It appears briefly at the bottom right."""

import tempfile
import time
import tkinter as tk
import unittest
from pathlib import Path

from deepdive.app import Panel, Worker
from deepdive.phrases import Phrases
from deepdive.tray import Tray, draw_icon
from deepdive.voice import VoiceError
from tests.test_features import FakeScreen


class FakeEar:
    says = ("click Bold", 0.95)

    def prepare(self, names, apps):
        self.names = names

    def start(self):
        self.open = True

    def stop(self):
        self.open = False
        if self.says is None:
            raise VoiceError("nothing was heard")
        return self.says

    def close(self):
        pass


class FakeServer:
    def start(self):
        return ""

    def stop(self):
        pass


class FakeWatch:
    def __init__(self):
        import threading

        self._stop, self.why = threading.Event(), ""

    def stopped(self):
        return self._stop.is_set()

    def begin(self):
        self._stop.clear()

    def mouse(self, on):
        pass


class App(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.screen, self.ear = FakeScreen(), FakeEar()
        self.screen.apps = lambda: [{"name": "Notepad", "id": "x"}]
        self.screen.close = lambda: None
        self.root = tk.Tk()

        def worker(tell):
            return Worker(tell, screen=self.screen, ear=self.ear, server=FakeServer(), watch=FakeWatch(), log=lambda row: None,
                          model=object(), phrases=Phrases(Path(d.name) / "p.json"), show=lambda el, what: self.shown.append(el.name))  # fmt: skip

        self.shown = []
        self.p = Panel(self.root, worker, tray=False)
        self.root.after_cancel(self.p._later.pop("_follow"))  # keep off the person's real windows
        self.p.worker.tap = 0
        self.addCleanup(self.p.quit)
        self.wait(lambda: not self.p.busy)
        self.p.target = 1

    def wait(self, done, limit=6):
        end = time.monotonic() + limit
        while not done():
            self.assertLess(time.monotonic(), end, self.text())
            self.root.update()
            time.sleep(0.01)

    def text(self):
        return self.p.story.get("1.0", "end")

    def ask_for(self, request, mode="live"):
        self.p.set_mode(mode)
        self.p.box.insert(0, request)
        self.p.submit()

    def test_starts_in_preview_and_changes_nothing(self):
        self.assertEqual(self.p.mode, "preview")
        self.ask_for("click Bold", "preview")
        self.wait(lambda: not self.p.busy)
        self.assertIn('Would press button "Bold"', self.text())
        self.assertEqual(self.screen.did, [])

    def test_live_and_guide(self):
        self.ask_for("click Bold", "guide")
        self.wait(lambda: not self.p.busy)
        self.assertEqual((self.shown, self.screen.did), (["Bold"], []))
        self.ask_for("click Bold", "live")
        self.wait(lambda: not self.p.busy)
        self.assertEqual(self.screen.did, [("press", 1, "Bold")])

    def test_risky_step_waits_for_the_button(self):
        for button, did in ((self.p.no, []), (self.p.yes, [("press", 1, "Send")])):
            self.ask_for("click Send")
            self.wait(lambda: self.p.question)
            self.assertTrue(self.p.card.winfo_manager())
            self.assertEqual(self.screen.did, [])
            button.invoke()
            self.wait(lambda: not self.p.busy)
            self.assertEqual(self.screen.did, did)
            self.assertFalse(self.p.card.winfo_manager())

    def test_stop_while_asking_means_no(self):
        self.ask_for("click Send")
        self.wait(lambda: self.p.question)
        self.p.go.invoke()
        self.wait(lambda: not self.p.busy)
        self.assertEqual(self.screen.did, [])
        self.assertIn("you pressed Stop", self.text())

    def test_talking(self):
        held = iter([True] * 5)
        self.p.talk(lambda: next(held, False))
        self.wait(lambda: 'Would press button "Bold"' in self.text() and not self.p.busy)
        self.assertFalse(self.ear.open)
        # Words it is unsure of go in the box; nothing runs.
        self.ear.says = ("click Send", 0.4)
        self.p.set_mode("live")
        self.p.talk(lambda: False)
        self.wait(lambda: self.p.box.get() == "click Send" and not self.p.busy)
        self.assertEqual(self.screen.did, [])
        self.ear.says = None
        self.p.talk(lambda: False)
        self.wait(lambda: "nothing was heard" in self.text() and not self.p.busy)

    def test_a_tap_opens_the_bar_without_the_microphone(self):
        self.p.worker.tap = 0.25
        self.ear.open = None
        self.p.hide()
        self.p.talk(lambda: False)
        self.wait(lambda: not self.p.busy)
        self.assertEqual((self.ear.open, self.root.state()), (None, "normal"))

    def test_grows_upward_and_shrinks_back(self):
        def edges():
            self.root.update()
            return self.root.winfo_height(), self.root.winfo_y() + self.root.winfo_height()

        height, bottom = edges()
        self.ask_for("click Send")
        self.wait(lambda: self.p.question)
        taller, same = edges()
        self.assertGreater(taller, height + 60)
        self.assertEqual(same, bottom)
        self.p.no.invoke()
        self.wait(lambda: not self.p.busy)
        self.assertLess(edges()[0], taller)

    def test_stop_while_listening_runs_nothing(self):
        self.p.set_mode("live")
        self.p.talk(lambda: True)
        self.wait(lambda: self.p.note.cget("text").startswith("Listening"))
        self.p.go.invoke()
        self.wait(lambda: not self.p.busy)
        self.assertEqual((self.ear.open, self.screen.did, self.p.box.get()), (False, [], ""))

    def test_stop_right_after_run(self):
        self.ask_for("click Bold")
        self.p.go.invoke()
        self.wait(lambda: not self.p.busy)
        self.assertEqual(self.screen.did, [])

    def test_tray_icon_and_shortcut(self):
        self.assertEqual(draw_icon("#FF0000")[:4], b"\0\0\1\0")
        t = Tray(lambda what: None, {"a": "#FF0000", "b": "#00FF00"}, tip="DeepDive test")
        self.assertTrue(t.hwnd and all(t._icons))
        t.state("b")
        t.close()
        self.assertFalse(t._thread.is_alive())


if __name__ == "__main__":
    unittest.main()
