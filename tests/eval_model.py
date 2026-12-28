"""How often does the local model pick the right control?

    python -m tests.eval_model            needs llama-server running
    python -m tests.eval_model --words    word matching alone, for comparison

Each run is kept in logs/: a .txt with what is printed, and a .jsonl with one line per
request holding the questions the model saw, what it answered, how sure it was and the time.

Instructions are worded so that the control's exact name is not in them, since
exact names never reach the model. The screens are made up for this test.
"""

from __future__ import annotations

import argparse
import json
import statistics
import time
from pathlib import Path

from deepdive.choose import MIN_CONFIDENCE, LlamaServer, candidates, choose, shortlist
from deepdive.screen import Element
from deepdive.steps import parse

LOGS = Path(__file__).resolve().parent.parent / "logs"


class Recorder:
    """Passes questions to the model and keeps what was asked and answered."""

    def __init__(self, model):
        self.model, self.calls = model, []

    def pick(self, question, names):
        name, p = self.model.pick(question, names)
        self.calls.append({"question": question, "answer": name, "p": round(p, 4)})
        return name, p

    def fits(self, question):
        p = self.model.fits(question)
        self.calls.append({"question": question, "fits": round(p, 4)})
        return p


SCREENS = {
    "Notes": "button New note|button Delete note|button Pin to top|button Export|field Find in notes|document Note text|"
    "menuitem File|menuitem Edit|menuitem View|checkbox Spell check|button Bold|button Italic|button Undo|button Redo",
    "Settings": "item Display|item Sound|item Network & internet|item Bluetooth & devices|item Personalization|item Accounts|"
    "item Time & language|item Accessibility|item Privacy & security|checkbox Night light|checkbox Airplane mode|"
    "combobox Screen resolution|button Check for updates|field Find a setting",
    "Media player": "button Play|button Next track|button Previous track|button Mute|button Shuffle|button Repeat|"
    "button Full screen|button Add to queue|tab Library|tab Playlists|field Search library|button Equalizer",
    "Mail": "button New message|button Archive|button Move to folder|button Mark as unread|button Flag|button Attach file|"
    "item Inbox|item Drafts|item Junk|field To|field Subject|document Message body|button Send|button Print",
    "Shop": "link Home|link Basket (2)|link Order history|link Help centre|button Add to basket|combobox Size|combobox Colour|"
    "button Write a review|button Compare|field Promo code|button Apply|link Delivery information|button Next image",
}
# (screen, instruction, right answer or None when nothing on screen fits)
CASES = [
    ("Notes", "create a fresh note", "New note"),
    ("Notes", "get rid of this note", "Delete note"),
    ("Notes", "keep this one at the top of the list", "Pin to top"),
    ("Notes", "make the text thicker", "Bold"),
    ("Notes", "reverse my last change", "Undo"),
    ("Notes", "turn off the red underlines for typos", "Spell check"),
    ("Notes", "slant the text", "Italic"),
    ("Notes", "book a flight to Rome", None),
    ("Settings", "make the screen warmer in the evening", "Night light"),
    ("Settings", "turn the volume settings on", "Sound"),
    ("Settings", "connect my wireless headphones", "Bluetooth & devices"),
    ("Settings", "change the wallpaper", "Personalization"),
    ("Settings", "switch off all wireless signals for the plane", "Airplane mode"),
    ("Settings", "see if there is a newer version of Windows", "Check for updates"),
    ("Settings", "fix the clock", "Time & language"),
    ("Settings", "join a Wi-Fi network", "Network & internet"),
    ("Media player", "silence it", "Mute"),
    ("Media player", "skip this song", "Next track"),
    ("Media player", "go back one song", "Previous track"),
    ("Media player", "play in random order", "Shuffle"),
    ("Media player", "make the video fill the monitor", "Full screen"),
    ("Media player", "boost the bass", "Equalizer"),
    ("Media player", "file my tax return", None),
    ("Mail", "write an email", "New message"),
    ("Mail", "show me unfinished emails", "Drafts"),
    ("Mail", "look at the spam", "Junk"),
    ("Mail", "include a document with this email", "Attach file"),
    ("Mail", "make a paper copy", "Print"),
    ("Mail", "pretend I have not read this", "Mark as unread"),
    ("Mail", "type quarterly report into the title line", "Subject"),
    ("Shop", "see what I am about to buy", "Basket (2)"),
    ("Shop", "check what I bought last year", "Order history"),
    ("Shop", "pick a different shade", "Colour"),
    ("Shop", "tell others what I think of this", "Write a review"),
    ("Shop", "find out when it will arrive", "Delivery information"),
    ("Shop", "type SAVE10 into the discount box", "Promo code"),
    ("Shop", "record a podcast", None),
]

# Written after the way of asking was chosen, to check it on requests it was not chosen with.
SCREENS |= {
    "Files": "button New folder|button Cut|button Copy|button Paste|button Rename|button Sort|button Details pane|"
    "item Downloads|item Pictures|item Recycle Bin|field Search files|button Up one level|menuitem Compress to ZIP|button Properties",
    "Browser": "button Back|button Reload|button Home|button Bookmark this page|button Downloads|button New tab|button Extensions|"
    "field Address bar|button Zoom out|button Zoom in|menuitem History|menuitem New private window|menuitem Save page as",
    "Calendar": "button Today|button Previous month|button Next month|button New event|tab Day|tab Week|tab Month|"
    "field Location|field Guests|checkbox All day|combobox Reminder|combobox Repeat|button Import",
    "Photo editor": "button Crop|button Rotate left|button Flip horizontal|button Remove red eye|slider Brightness|slider Contrast|"
    "slider Sharpness|button Black and white|button Add text|button Reset all|button Compare with original|button Resize",
    "Chat": "button Start video call|button Start voice call|button Emoji|button Attach|field Message|button Mute notifications|"
    "button Block contact|item Archived chats|button New group|field Search chats|button Record voice message|button View profile",
}
NEW_CASES = [
    ("Files", "make this file smaller to email it", "Compress to ZIP"),
    ("Files", "give this file a different title", "Rename"),
    ("Files", "find something I deleted", "Recycle Bin"),
    ("Files", "see the photos folder", "Pictures"),
    ("Files", "put the files in alphabetical order", "Sort"),
    ("Files", "go to the parent folder", "Up one level"),
    ("Files", "translate this to French", None),
    ("Browser", "remember this site for later", "Bookmark this page"),
    ("Browser", "make the letters on the page bigger", "Zoom in"),
    ("Browser", "see which sites I visited yesterday", "History"),
    ("Browser", "surf without leaving a trace", "New private window"),
    ("Browser", "the page is stuck, load it again", "Reload"),
    ("Browser", "return to the page I was on before", "Back"),
    ("Calendar", "schedule a meeting", "New event"),
    ("Calendar", "invite somebody", "Guests"),
    ("Calendar", "alert me ten minutes early", "Reminder"),
    ("Calendar", "make it happen every Monday", "Repeat"),
    ("Calendar", "show seven days at once", "Week"),
    ("Calendar", "water the plants", None),
    ("Photo editor", "cut off the edges of the picture", "Crop"),
    ("Photo editor", "make the picture lighter", "Brightness"),
    ("Photo editor", "take the colour out", "Black and white"),
    ("Photo editor", "mirror the image", "Flip horizontal"),
    ("Photo editor", "write a caption on it", "Add text"),
    ("Photo editor", "undo every edit I made", "Reset all"),
    ("Chat", "talk face to face", "Start video call"),
    ("Chat", "stop this chat from buzzing", "Mute notifications"),
    ("Chat", "send a smiley", "Emoji"),
    ("Chat", "never hear from this person again", "Block contact"),
    ("Chat", "renew my passport", None),
]


def screen(name: str) -> tuple[Element, ...]:
    rows = [r.split(" ", 1) for r in SCREENS[name].split("|")]
    return tuple(Element(i, role, label, rect=(0, 20 * i, 100, 18)) for i, (role, label) in enumerate(rows, 1))


def main() -> None:
    p = argparse.ArgumentParser()
    p.add_argument("--words", action="store_true")
    p.add_argument("--new", action="store_true", help="use the 30 newer requests instead of the first 37")
    p.add_argument("--server", default="http://127.0.0.1:9931")
    a = p.parse_args()
    model = None if a.words else Recorder(LlamaServer(a.server))
    cases = NEW_CASES if a.new else CASES
    LOGS.mkdir(exist_ok=True)
    base = LOGS / f"eval-{'words' if a.words else 'model'}-{'new' if a.new else 'first'}-{time.strftime('%Y%m%d-%H%M%S')}"
    text, rows = base.with_suffix(".txt").open("w", encoding="utf-8"), base.with_suffix(".jsonl").open("w", encoding="utf-8")

    def say(line: str) -> None:
        print(line)
        print(line, file=text, flush=True)

    right = sure = sure_right = 0
    times = []
    for title, instruction, want in cases:
        step, elements = parse(instruction), screen(title)
        if a.words:
            best = shortlist(step, candidates(step, elements))[:1]
            got, conf, how, ms = best[0].name if best else None, 0.0, "words", 0.0
        else:
            model.calls = []
            t = time.perf_counter()
            pick = choose(step, title, elements, model)
            ms = (time.perf_counter() - t) * 1000
            times.append(ms)
            got, conf, how = pick.element.name if pick.element else None, pick.confidence, pick.how
        ok = got == want
        row = {"screen": title, "instruction": instruction, "wanted": want, "got": got, "right": ok, "how": how}
        row |= {"confidence": round(conf, 4), "ms": round(ms, 1), "calls": model.calls if model else []}
        print(json.dumps(row, ensure_ascii=False), file=rows, flush=True)
        right += ok
        sure += conf >= MIN_CONFIDENCE
        sure_right += ok and conf >= MIN_CONFIDENCE
        say(f"{'ok   ' if ok else 'WRONG'} {conf:4.0%}  {instruction}  ->  {got or 'none of these'}" + ("" if ok else f"  (wanted {want or 'none of these'})"))
    say(f"\nright: {right}/{len(cases)}")
    if times:
        say(f"when at least {MIN_CONFIDENCE:.0%} sure: {sure_right}/{sure} right; the other {len(cases) - sure} would be put to you first")
        say(f"time per choice: median {statistics.median(times):.0f} ms, slowest {max(times):.0f} ms")
    print(f"logs: {base}.txt and .jsonl")


if __name__ == "__main__":
    main()
