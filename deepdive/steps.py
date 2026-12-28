"""Turns a request into small steps without a model.

A 0.8B model is poor at planning, so it never plans. Requests are split on
plain connecting words, and each step is one of a few fixed shapes. The model
is only asked "which of these controls?" when the words do not settle it.
"""

from __future__ import annotations

import re
from dataclasses import dataclass

VERBS = (
    "open|launch|start|click|press|tap|hit|select|choose|check|uncheck|tick|untick|toggle|turn|enable|disable|"
    "type|write|enter|search|scroll|go|switch|show|expand|close|save|wait|zoom|undo|reload|right[ -]click|double[ -]click"
)
_SPLIT = re.compile(rf"\s*(?:;|\n|,?\s+(?:and\s+)?then\s+|,?\s+and\s+(?=(?:{VERBS})\b)|,\s*(?=(?:{VERBS})\b))\s*", re.I)
_QUOTED = re.compile(r"\"[^\"]*\"|“[^”]*”|(?<!\w)'[^']*'(?!\w)")
_POLITE = re.compile(r"^(?:please|can you|could you|now|first|finally)\s+", re.I)

# Names people say -> SendKeys codes.
_KEYS = {
    "enter": "{ENTER}", "return": "{ENTER}", "tab": "{TAB}", "escape": "{ESC}", "esc": "{ESC}",
    "backspace": "{BACKSPACE}", "delete": "{DELETE}", "space": " ", "up": "{UP}", "down": "{DOWN}",
    "left": "{LEFT}", "right": "{RIGHT}", "home": "{HOME}", "end": "{END}",
    "page up": "{PGUP}", "page down": "{PGDN}", **{f"f{i}": f"{{F{i}}}" for i in range(1, 13)},
}  # fmt: skip
_MODS = {"ctrl": "^", "control": "^", "alt": "%", "shift": "+"}


@dataclass(frozen=True)
class Step:
    kind: str  # open | keys | scroll | type | press
    raw: str
    target: str = ""  # app name, key name, or the words describing the control
    text: str = ""  # what to type
    keys: str = ""
    notches: int = 0
    seconds: float = 0  # wait
    scale: float = 1  # again: how much of the last scroll
    click: str = "left"  # left | right | double
    browser: bool = False  # these keys mean something else outside a web browser


# Whole phrases that are one shortcut: (pattern, keys, only in a browser).
_SHORTCUTS = [
    (r"(?:go to |switch to )?(?:the )?next tab", "^{TAB}", False),
    (r"(?:go to |switch to )?(?:the )?previous tab", "^+{TAB}", False),
    (r"zoom in", "^{ADD}", False),
    (r"zoom out", "^{SUBTRACT}", False),
    (r"undo(?: that| it)?", "^z", False),
    (r"go back", "%{LEFT}", True),
    (r"go forward", "%{RIGHT}", True),
    (r"(?:reload|refresh)(?: the| this)?(?: page)?", "{F5}", True),
    (r"(?:open )?(?:a )?new tab", "^t", True),
    (r"find (?:on|in) (?:the|this) page", "^f", True),
]
_COUNTS = {"a": 1, "one": 1, "two": 2, "three": 3, "four": 4, "five": 5}


def _instant(s: str, raw: str) -> Step | None:
    for pattern, keys, browser in _SHORTCUTS:
        if re.fullmatch(pattern, s, re.I):
            return Step("keys", raw, target=s.lower(), keys=keys, browser=browser)
    if m := re.fullmatch(r"(?:(?:scroll|go)\s+(up|down)\s+(a|one|two|three|four|five|\d)\s+pages?|page\s+(up|down))", s, re.I):
        way = (m[1] or m[3]).lower()
        n = _COUNTS.get((m[2] or "a").lower()) or int(m[2])
        return Step("keys", raw, target=s.lower(), keys=f"{{{'PGUP' if way == 'up' else 'PGDN'} {n}}}")
    if re.fullmatch(r"again|once more|keep going|more", s, re.I):
        return Step("again", raw)
    if re.fullmatch(r"a (?:little|bit) more", s, re.I):
        return Step("again", raw, scale=0.5)
    if m := re.fullmatch(r"wait(?:\s+(?:for\s+)?(\d+(?:\.\d+)?)\s*(?:s|secs?|seconds?)?)?", s, re.I):
        return Step("wait", raw, seconds=min(float(m[1] or 1), 30))
    if m := re.fullmatch(r"switch\s+to\s+(?:the\s+)?(.+?)(?:\s+window)?", s, re.I):
        return Step("switch", raw, target=_unquote(m[1]))
    return None


def _unquote(s: str) -> str:
    s = s.strip()
    return s[1:-1] if len(s) >= 2 and _QUOTED.fullmatch(s) else s


def split(request: str) -> list[str]:
    """Split into steps; text inside quotes is never split."""
    held: list[str] = []

    def hold(m: re.Match) -> str:
        held.append(m.group())
        return f"\x00{len(held) - 1}\x00"

    masked = _QUOTED.sub(hold, request)
    parts = [re.sub(r"\x00(\d+)\x00", lambda m: held[int(m[1])], p).strip(" ,") for p in _SPLIT.split(masked)]
    return [p for p in parts if p]


def key_code(name: str) -> str | None:
    parts = [p.strip() for p in name.lower().removesuffix(" key").split("+")]
    *mods, key = parts
    if any(m not in _MODS for m in mods):
        return None
    if key in _KEYS:
        code = _KEYS[key]
    elif mods and re.fullmatch(r"[a-z0-9]", key):
        code = key
    else:
        return None
    return "".join(_MODS[m] for m in mods) + code


def parse(raw: str) -> Step:
    s = _POLITE.sub("", raw.strip()).rstrip(".!") if not raw.rstrip().endswith(("'", '"', "”")) else raw.strip()
    if step := _instant(s, raw):
        return step
    if m := re.fullmatch(r"(?:open|launch|start)\s+(?:the\s+)?(.+?)(?:\s+app)?", s, re.I):
        # "open the File menu" is a control on screen, not an app.
        if not re.search(r"\b(menu|tab|link|button|folder|file|settings page)$", m[1], re.I):
            return Step("open", raw, target=_unquote(m[1]))
    if m := re.fullmatch(r"scroll\s+(up|down)(?:\s+(\d{1,2}))?.*", s, re.I):
        n = min(int(m[2] or 3), 30)
        return Step("scroll", raw, notches=n if m[1].lower() == "up" else -n)
    if m := re.fullmatch(r"(?:press|hit)\s+(.+)", s, re.I):
        if code := key_code(m[1]):
            return Step("keys", raw, target=m[1].lower().removesuffix(" key"), keys=code)
    if m := re.fullmatch(r"search\s+(?:for\s+)?(.+)", s, re.I):
        return Step("type", raw, target="search", text=_unquote(m[1]))
    if m := re.match(r"(?:type|write|enter)\s+", s, re.I):
        rest = s[m.end() :]
        # Quoted text settles where the text ends; otherwise use the last "in(to)".
        q = _QUOTED.match(rest)
        if q:
            where = re.sub(r"^\s*(?:in|into|to)\s+(?:the\s+)?", "", rest[q.end() :], flags=re.I)
            return Step("type", raw, target=where.strip(), text=_unquote(q.group()))
        w = re.fullmatch(r"(.+)\s+(?:into|in)\s+(?:the\s+)?(.+)", rest, re.I)
        return Step("type", raw, target=w[2], text=w[1]) if w else Step("type", raw, text=rest)
    click = "left"
    if m := re.match(r"(right|double)[ -]click\s+(?:on\s+)?(?:the\s+)?", s, re.I):
        click, s = m[1].lower(), s[m.end() :]
    target = re.sub(r"^(?:click|press|tap|hit|select|choose|open|show)\s+(?:on\s+)?(?:the\s+)?", "", s, flags=re.I)
    return Step("press", raw, target=_unquote(target), click=click)
