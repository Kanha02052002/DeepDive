"""Timing logs. One JSON line per step, kept on this computer, without typed text or window titles."""

from __future__ import annotations

import json
import time
from pathlib import Path

FOLDER = Path(__file__).resolve().parent.parent / "runs"
TIMES = ("look_ms", "choose_ms", "act_ms", "seen_ms")


class RunLog:
    def __init__(self, folder: Path = FOLDER) -> None:
        folder.mkdir(exist_ok=True)
        self.path = folder / f"{time.strftime('%Y%m%d-%H%M%S')}.jsonl"

    def __call__(self, row: dict) -> None:
        with self.path.open("a", encoding="utf-8") as f:
            f.write(json.dumps({"at": time.strftime("%H:%M:%S"), **row}, ensure_ascii=False) + "\n")


def replay(path: Path | None = None, folder: Path = FOLDER) -> str:
    path = path or max(folder.glob("*.jsonl"), default=None)
    if path is None:
        return "No runs yet."
    rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
    out = [path.name, f"{'step':8} {'control':28} {'chosen by':10} {'sure':>5} {'look':>6} {'choose':>7} {'act':>6} {'seen':>6}  result"]
    for r in rows:
        sure = f"{r['confidence']:.0%}" if "confidence" in r else ""
        look, choose, act, seen = (f"{r[k]:.0f}" if k in r else "" for k in TIMES)
        out.append(
            f"{r['kind']:8} {r.get('control', '')[:28]:28} {r.get('how', '')[:10]:10} {sure:>5} {look:>6} {choose:>7} {act:>6} {seen:>6}  {r['result']}"
        )
    return "\n".join(out + ["times are in ms"])
