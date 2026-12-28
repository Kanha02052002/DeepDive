"""Phrases, logs, instant commands, MCP and pointing, without a real app or model."""

import json
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

from deepdive.__main__ import frame
from deepdive.agent import Agent, Watch
from deepdive.mcp_server import Server
from deepdive.phrases import Phrases
from deepdive.runs import RunLog, replay
from deepdive.safety import check
from deepdive.screen import Element, Snapshot
from deepdive.steps import parse
from deepdive.voice import speak


class FakeScreen:
    def __init__(self, app="notepad"):
        self.did = []
        self.wins = [{"hwnd": 1, "owner": 0, "pid": 1, "title": "Doc", "cls": "", "app": app},
                     {"hwnd": 2, "owner": 0, "pid": 2, "title": "Inbox", "cls": "", "app": "mail"}]  # fmt: skip

    def windows(self):
        return [dict(w) for w in self.wins]

    def snapshot(self, hwnd):
        els = (Element(1, "button", "Bold"), Element(2, "button", "Send"), Element(3, "field", "Name", focused=True),
               Element(4, "button", f"n{len(self.did)}"))  # fmt: skip
        return Snapshot("Doc", els)

    def __getattr__(self, name):
        return lambda *a, **k: self.did.append((name, *[x.name if isinstance(x, Element) else x for x in a], *k.values()))


class Features(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.dir = Path(d.name)

    def agent(self, app="notepad", **k):
        self.screen, self.said = FakeScreen(app), []
        a = Agent(self.screen, None, **{"live": True, "say": self.said.append, **k})
        a.pick_window("Doc")
        return a

    def test_taught_phrases(self):
        p = Phrases(self.dir / "p.json")
        p.teach("make it loud", "click Bold")
        p.teach("make it loud", "click Send", app="Mail")
        p.teach("loop", "loop")
        p = Phrases(self.dir / "p.json")  # from disk
        self.assertEqual((p.meaning("Make it LOUD!", "notepad"), p.meaning("make it loud", "mail")), ("click Bold", "click Send"))
        a = self.agent(phrases=p)
        self.assertTrue(a.run("make it loud"), self.said)
        self.assertEqual(self.screen.did[0], ("press", 1, "Bold"))
        # A phrase cannot get round the safety check, and cannot call itself for ever.
        p.teach("finish", "click Send")
        a = self.agent(phrases=p)
        self.assertFalse(a.run("finish"))
        self.assertEqual(self.screen.did, [])
        self.assertFalse(self.agent(phrases=p).run("loop"))
        self.assertTrue(p.forget("LOOP") and not p.forget("loop"))

    def test_browser_shortcuts_only_in_a_browser(self):
        self.assertTrue(self.agent("chrome").run("go back"))
        self.assertEqual(self.screen.did, [("keys", 1, "%{LEFT}")])
        self.assertFalse(self.agent("notepad").run("go back"))
        self.assertEqual(self.screen.did, [])

    def test_again_and_a_little_more(self):
        a = self.agent()
        self.assertFalse(a.run("again"))
        self.assertTrue(a.run("scroll down 6") and a.run("again") and a.run("a little more"), self.said)
        self.assertEqual([d[2] for d in self.screen.did], [-6, -6, -3])

    def test_right_and_double_click(self):
        self.assertTrue(self.agent().run("right click Bold then double-click Bold"), self.said)
        self.assertEqual([d for d in self.screen.did if d[0] == "click"], [("click", 1, "Bold", True, 1), ("click", 1, "Bold", False, 2)])

    def test_switch_wait_and_stop(self):
        a = self.agent()
        self.assertTrue(a.run("switch to inbox then wait 0.1 seconds"), self.said)
        self.assertEqual((a.window["hwnd"], self.screen.did), (2, [("activate", 2)]))
        begun = time.monotonic()
        a = self.agent(stopped=lambda: time.monotonic() - begun > 0.2)
        self.assertFalse(a.run("wait 20 seconds then click Bold"))
        self.assertLess(time.monotonic() - begun, 2)
        self.assertEqual(self.screen.did, [])

    def test_risk_words_in_other_languages(self):
        for name in ("Eliminar", "Supprimer", "Löschen", "Enviar mensaje", "Elimina"):
            with self.subTest(name):
                self.assertEqual(check(parse("click x"), Element(1, "button", name), "notepad")[0], "ask")

    def test_log_keeps_no_typed_text(self):
        log = RunLog(self.dir)
        self.assertTrue(self.agent(log=log).run("type my secret plan into Name then click Bold"), self.said)
        text = log.path.read_text(encoding="utf-8")
        self.assertEqual(len(text.splitlines()), 2)
        self.assertNotIn("secret", text)
        self.assertIn('button "Bold"', replay(folder=self.dir))

    def test_guide_points_and_leaves_it(self):
        shown = []
        self.assertTrue(self.agent(live=False, show=lambda el, what: shown.append(el.name)).run("click Bold"))
        self.assertEqual((shown, self.screen.did), (["Bold"], []))
        frame(Element(1, "button", "x", rect=(60, 60, 120, 30)), "DeepDive test", seconds=0.5)

    def test_mcp(self):
        def call(server, tool, **args):
            r = server.answer({"id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}})["result"]
            return r["content"][0]["text"], r["isError"]

        quiet, live = Server(FakeScreen(), None, live=False), Server(FakeScreen(), None, live=True)
        self.assertTrue(call(quiet, "do", window="Doc", request="click Bold")[1])
        self.assertIn('button "Bold"', call(quiet, "look", window="Doc")[0])
        self.assertIn("would press", call(quiet, "preview", window="Doc", request="click Bold")[0])
        self.assertIn("finished", call(live, "do", window="Doc", request="click Bold")[0])
        done = len(live.screen.did)
        self.assertIn("needs the person's approval", call(live, "do", window="Doc", request="click Send")[0])
        self.assertEqual(len(live.screen.did), done)
        self.assertTrue(call(live, "do", window="", request="click Bold")[1])

    def test_mcp_over_stdio(self):
        lines = [{"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}, {"jsonrpc": "2.0", "method": "notifications/initialized"},
                 {"jsonrpc": "2.0", "id": 2, "method": "tools/list"}]  # fmt: skip
        out = subprocess.run([sys.executable, "-m", "deepdive", "mcp"], input="\n".join(map(json.dumps, lines)), capture_output=True, text=True, timeout=30).stdout
        first, second = map(json.loads, out.splitlines())
        self.assertEqual((first["result"]["serverInfo"]["name"], [t["name"] for t in second["result"]["tools"]]), ("deepdive", ["windows", "look", "preview"]))

    def test_moving_the_mouse_stops_a_run(self):
        class FakeMouse(Watch):
            at = (100, 100)

            def _where(self):
                return self.at

        w = FakeMouse()
        w.at = (500, 500)  # not being watched yet
        time.sleep(0.1)
        self.assertFalse(w.stopped())
        w.mouse(True)
        w.at = (510, 505)  # a nudge
        time.sleep(0.1)
        self.assertFalse(w.stopped())
        w.at = (700, 500)
        time.sleep(0.1)
        self.assertTrue(w.stopped())
        self.assertIn("mouse", w.why)
        w.mouse(False)
        w.begin()
        self.assertFalse(w.stopped())

    def test_speaks(self):
        wav = self.dir / "out.wav"
        speak("Done; $(Get-Date) 'quoted'", str(wav))
        self.assertGreater(wav.stat().st_size, 10_000)


class Keys(unittest.TestCase):
    def test_only_a_person_typing_counts(self):
        import ctypes
        import time

        from deepdive.keyboard import RealKeys

        for programs_too in (False, True):
            seen = []
            k = RealKeys(lambda: seen.append(1), programs_too)
            ctypes.windll.user32.keybd_event(0x87, 0, 0, 0)  # F24, which nothing uses
            ctypes.windll.user32.keybd_event(0x87, 0, 2, 0)
            time.sleep(0.2)
            k.close()
            self.assertFalse(k._thread.is_alive())
            if programs_too:
                self.assertTrue(seen)
            # (a person may really be typing during this test, so silence is not asserted here)


if __name__ == "__main__":
    unittest.main()
