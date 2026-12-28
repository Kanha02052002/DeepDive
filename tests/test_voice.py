"""Voice, with computer-generated speech from a file. The microphone is never opened."""

import subprocess
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from deepdive.voice import Ear, VoiceError, listen, sayable, tidy

NAMES = ["File", "Edit", "View", "Bold", "Italic", "Settings", "Save draft", "Network & internet", "Dark theme"]
APPS = ["Notepad", "Calculator", "Paint", "Settings"]
SAID = ["open notepad", "click bold", "click the dark theme", "open the view", "press control s", "scroll down",
        "click network internet", "select save draft", "type hello world", "search for red shoes"]  # fmt: skip


def speak(folder: Path, phrases: list[str]) -> list[str]:
    files = [str(folder / f"{i}.wav") for i in range(len(phrases))]
    lines = ["Add-Type -AssemblyName System.Speech", "$s = New-Object System.Speech.Synthesis.SpeechSynthesizer"]
    for f, p in zip(files, phrases):
        lines.append(f"$s.SetOutputToWaveFile('{f}'); $s.Speak('{p}')")
    subprocess.run(["powershell.exe", "-NoProfile", "-Command", "; ".join(lines) + "; $s.Dispose()"], check=True, timeout=60)
    return files


class Voice(unittest.TestCase):
    def test_words(self):
        self.assertEqual(tidy("press control s"), "press ctrl+s")
        self.assertEqual(sayable(["Bold ★", "", "★", "Bold", "x" * 50]), ["Bold"])

    def test_hears_commands(self):
        with tempfile.TemporaryDirectory() as d:
            files = speak(Path(d), SAID)

            def hear(f):
                try:
                    return listen(NAMES, APPS, f)
                except VoiceError as e:
                    return f"({e})", 0.0

            with ThreadPoolExecutor(4) as ex:
                heard = list(ex.map(hear, files))
        right = sum(h.lower() == tidy(s) for s, (h, _) in zip(SAID, heard))
        for s, (h, c) in zip(SAID, heard):
            print(f"  said: {s:26} heard: {h}  ({c:.0%})")
        print(f"  {right}/{len(SAID)} exactly right")
        self.assertGreaterEqual(right, 8)

    def test_hold_to_talk(self):
        with tempfile.TemporaryDirectory() as d:
            files = speak(Path(d), ["click bold", "scroll down"])
            ear = Ear()
            self.addCleanup(ear.close)
            ear.prepare(NAMES, APPS)
            for f, want in zip(files, ("click Bold", "scroll down")):
                ear.start(f)
                self.assertEqual(ear.stop()[0], want)
            ear.close()


if __name__ == "__main__":
    unittest.main()
