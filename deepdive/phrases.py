"""Phrases the person teaches: their own words for a request, everywhere or in one app.

A tiny model cannot follow long notes, but it does not have to: a taught phrase is
swapped for the request it stands for, and that request passes every normal check.
"""

from __future__ import annotations

import json
import os
import re
from pathlib import Path


def _key(s: str) -> str:
    return " ".join(re.findall(r"\w+", s.lower()))


class Phrases:
    def __init__(self, path: Path | None = None) -> None:
        self.path = path or Path.home() / ".deepdive" / "phrases.json"
        self.items: list[dict] = json.loads(self.path.read_text(encoding="utf-8")) if self.path.exists() else []

    def _save(self) -> None:
        self.path.parent.mkdir(parents=True, exist_ok=True)
        part = self.path.with_suffix(".part")
        part.write_text(json.dumps(self.items, indent=2, ensure_ascii=False), encoding="utf-8")
        os.replace(part, self.path)

    def teach(self, phrase: str, request: str, app: str = "") -> None:
        if not _key(phrase) or not request.strip():
            raise ValueError("a phrase and what it means are both needed")
        self.forget(phrase, app)
        self.items.append({"phrase": phrase, "request": request, "app": app})
        self._save()

    def forget(self, phrase: str, app: str = "") -> bool:
        keep = [i for i in self.items if (_key(i["phrase"]), i["app"].lower()) != (_key(phrase), app.lower())]
        gone = len(keep) < len(self.items)
        self.items = keep
        if gone:
            self._save()
        return gone

    def meaning(self, said: str, app: str) -> str | None:
        """What `said` stands for here; a phrase for this app wins over a general one."""
        hits = [i for i in self.items if _key(i["phrase"]) == _key(said) and i["app"].lower() in ("", app.lower())]
        return max(hits, key=lambda i: bool(i["app"]))["request"] if hits else None
