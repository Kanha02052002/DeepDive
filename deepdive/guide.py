"""Guide mode: points at a control on screen."""

from __future__ import annotations

import json
import subprocess
from pathlib import Path

from .screen import CREATE_NO_WINDOW


def frame(el, what: str, seconds: float = 3) -> None:
    """Guide mode: point at the control and leave it alone."""
    p = subprocess.Popen(
        ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(Path(__file__).with_name("point.ps1"))],
        stdin=subprocess.PIPE, text=True, creationflags=CREATE_NO_WINDOW,
    )  # fmt: skip
    p.communicate(json.dumps({"rect": el.rect, "label": what[:60], "seconds": seconds}) + "\n", timeout=seconds + 20)
