"""Drives a real Windows window that the test opens itself. The model is faked."""

import os
import subprocess
import time
import unittest
from pathlib import Path

from deepdive.agent import Agent
from deepdive.choose import LlamaServer, ModelError
from deepdive.screen import Screen, ScreenError
from tests.test_logic import FakeModel

TITLE = f"DeepDive test window {os.getpid()}"


class TestScreen(Screen):
    """PowerShell draws the test windows, and PowerShell is off limits to the agent; give them another app name."""

    def windows(self):
        return [{**w, "app": "demo"} if w["title"].startswith(TITLE) else w for w in super().windows()]


class Window(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.form = subprocess.Popen(
            ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
             str(Path(__file__).with_name("demo_form.ps1")), "-Title", TITLE],
            creationflags=0x08000000,
        )  # fmt: skip
        cls.addClassCleanup(cls.form.wait)
        cls.addClassCleanup(cls.form.kill)
        cls.screen = TestScreen()
        cls.addClassCleanup(cls.screen.close)
        for _ in range(100):
            if any(w["title"] == TITLE for w in cls.screen.windows()):
                return
            time.sleep(0.2)
        raise RuntimeError("the test window did not open")

    def agent(self, model=None, live=True, answer=False):
        self.said, self.asked = [], []
        a = Agent(self.screen, model, live=live, say=self.said.append, ask=lambda q: (self.asked.append(q), answer)[1])
        a.window = next(w for w in self.screen.windows() if w["title"] == TITLE)
        return a

    def state(self, a):
        return {e.autoid: e for e in self.screen.snapshot(a.window["hwnd"]).elements}

    def test_types_and_presses(self):
        a = self.agent()
        self.assertTrue(a.run("type \"héllo (1+1)\" into Title and click Save draft"), self.said)
        s = self.state(a)
        self.assertEqual((s["title"].value, s["status"].name), ("héllo (1+1)", "Status: saved"))
        self.assertEqual(self.asked, [])

    def test_model_choice_toggles_checkbox(self):
        a = self.agent(FakeModel("Dark theme"))
        before = self.state(a)["dark"].state
        self.assertTrue(a.run("make the background black"), self.said)
        self.assertNotEqual(self.state(a)["dark"].state, before)

    def test_delete_needs_a_yes(self):
        a = self.agent(answer=False)
        self.assertFalse(a.run("click Delete draft"))
        self.assertEqual(len(self.asked), 1)
        self.assertNotEqual(self.state(a)["status"].name, "Status: deleted")
        a = self.agent(answer=True)
        self.assertTrue(a.run("click Delete draft"), self.said)
        self.assertEqual(self.state(a)["status"].name, "Status: deleted")

    def test_password_field_is_refused_twice(self):
        a = self.agent()
        self.assertFalse(a.run("type hunter2 into Secret"))
        pw = self.state(a)["pw"]
        self.assertEqual((pw.password, pw.value), (True, ""))
        with self.assertRaisesRegex(ScreenError, "password_field"):
            self.screen.type(a.window["hwnd"], pw, "x")

    def test_preview_changes_nothing(self):
        a = self.agent(live=False)
        before = self.screen.snapshot(a.window["hwnd"]).signature()
        self.assertTrue(a.run("type zzz into Search"), self.said)
        self.assertEqual(self.screen.snapshot(a.window["hwnd"]).signature(), before)

    def test_stale_target_is_refused(self):
        a = self.agent()
        el = self.state(a)["save"]
        with self.assertRaisesRegex(ScreenError, "stale_target"):
            self.screen.press(a.window["hwnd"], type(el)(el.id, el.role, "Something else"))

    def test_powershell_windows_are_off_limits(self):
        a = self.agent()
        a.window["app"] = "powershell"
        self.assertFalse(a.run("click Save draft"))
        self.assertIn("terminal", self.said[-1])

    def test_follows_a_window_it_opens(self):
        a = self.agent()
        main = dict(a.window)
        self.assertTrue(a.run("click Details then click Refresh"), self.said)
        a.window = main
        self.assertEqual(self.state(a)["status"].name, "Status: refreshed")

    def test_looks_again_when_the_screen_changed(self):
        a = self.agent()
        press, calls = self.screen.press, []

        def flaky(hwnd, el):
            calls.append(el.name)
            if len(calls) == 1:
                raise ScreenError("stale_target")
            return press(hwnd, el)

        self.screen.press = flaky
        self.addCleanup(delattr, self.screen, "press")
        self.assertTrue(a.run("click Save draft"), self.said)
        self.assertEqual(calls, ["Save draft"] * 2)

    def test_existing_text_is_not_added_to_unasked(self):
        a = self.agent()
        self.assertTrue(a.run("type abc into Search and type def into Search"), self.said)
        self.assertEqual((self.state(a)["search"].value, self.asked), ("abcdef", []))
        b = self.agent(answer=False)
        self.assertFalse(b.run("type ghi into Search"))
        self.assertIn("already has text", self.asked[0])
        self.assertEqual(self.state(b)["search"].value, "abcdef")

    def test_real_model(self):
        model = LlamaServer()
        try:
            model.fits("Is water wet?")
        except ModelError:
            self.skipTest("the model server is not running")
        a = self.agent(model, answer=False)
        before = self.state(a)["dark"].state
        a.run("make the background black")
        print("\nreal model:", *self.said, sep="\n  ")
        self.assertIn('chose checkbox "Dark theme"', self.said[1])
        # It may act alone or ask first, but must not act without one or the other.
        self.assertEqual(self.state(a)["dark"].state != before, not self.asked)

    def test_speed(self):
        hwnd = self.agent().window["hwnd"]
        t = time.perf_counter()
        for _ in range(5):
            self.screen.snapshot(hwnd)
        ms = (time.perf_counter() - t) * 200
        print(f"\nscreen read: {ms:.0f} ms")
        self.assertLess(ms, 1000)


if __name__ == "__main__":
    unittest.main()
