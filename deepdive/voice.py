"""One spoken request to text, offline, with the recogniser that comes with Windows."""

from __future__ import annotations

import json
import re
import subprocess
from pathlib import Path

from .screen import CREATE_NO_WINDOW, Helper, ScreenError


class VoiceError(RuntimeError):
    pass


def sayable(names: list[str], limit: int = 150) -> list[str]:
    """Names a person could read out, without symbols the recogniser cannot use."""
    out = []
    for n in names:
        n = " ".join(re.sub(r"[^A-Za-z0-9' ]+", " ", n).split())
        if n and len(n) <= 40 and n not in out:
            out.append(n)
    return out[:limit]


def tidy(text: str) -> str:
    return re.sub(r"\bcontrol ([a-z])$", r"ctrl+\1", text.strip(), flags=re.I)


class Ear(Helper):
    """The recogniser, kept warm so the first word is not lost. The microphone is open only between start and stop."""

    script = Path(__file__).with_name("ear.ps1")

    def _heard(self, op: str, wav: str | None) -> tuple[str, float]:
        try:
            r = self.call(op, timeout=20, wav=wav or "")
        except ScreenError as e:
            raise VoiceError(str(e)) from e
        if not r["text"]:
            raise VoiceError("nothing was heard")
        return tidy(r["text"]), r["confidence"]

    def prepare(self, names: list[str], apps: list[str]) -> None:
        self.call("prepare", timeout=20, names=sayable(names), apps=sayable(apps))

    def start(self, wav: str | None = None) -> None:
        self.call("start", wav=wav or "")

    def stop(self) -> tuple[str, float]:
        return self._heard("stop", None)

    def once(self, wav: str | None = None) -> tuple[str, float]:
        """Listen until the person pauses."""
        return self._heard("once", wav)


def listen(names: list[str], apps: list[str], wav: str | None = None) -> tuple[str, float]:
    """One request: the words heard and the recogniser's own confidence. `wav` replaces the microphone."""
    ear = Ear()
    try:
        ear.prepare(names, apps)
        return ear.once(wav)
    finally:
        ear.close()


def _powershell(script: str, text: str = "") -> str:
    done = subprocess.run(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", script],
        input=text, capture_output=True, text=True, encoding="utf-8", timeout=60, creationflags=CREATE_NO_WINDOW,
    )  # fmt: skip
    if done.returncode:
        raise VoiceError(done.stderr.strip()[:200])
    return done.stdout.strip()


def recognizers() -> str:
    found = _powershell(
        "Add-Type -AssemblyName System.Speech; "
        "[Speech.Recognition.SpeechRecognitionEngine]::InstalledRecognizers() | % { $_.Culture.Name }"
    )
    if "en-US" not in found:
        raise VoiceError("Windows has no en-US speech recogniser installed")
    return ", ".join(found.split())


def speak(text: str, wav: str = "") -> None:
    """Read text aloud with a Windows voice, or into a file."""
    # The text goes in as JSON data, never as part of the script.
    _powershell(
        "$q = [Console]::In.ReadToEnd() | ConvertFrom-Json; Add-Type -AssemblyName System.Speech; "
        "$s = New-Object Speech.Synthesis.SpeechSynthesizer; if ($q.wav) { $s.SetOutputToWaveFile($q.wav) }; "
        "$s.Speak([string]$q.text); $s.Dispose()",
        json.dumps({"text": text, "wav": wav}),
    )
