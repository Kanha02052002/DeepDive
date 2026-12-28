"""Decides allow / ask / deny in plain code. The model has no say here.

On-screen text can be written by anyone (a web page, an email), so a name can
only make a check stricter, never looser.
"""

from __future__ import annotations

import re
import unicodedata

from .screen import Element
from .steps import Step

_RISKY = re.compile(
    r"\b(send|submit|reply|forward|publish|post|tweet|share|upload|delete|remove|erase|trash|empty|discard|"
    r"uninstall|format|reset|buy|purchase|pay|payment|checkout|order|transfer|subscribe|unsubscribe|"
    r"sign ?(?:in|out|up)|log ?(?:in|out)|password|passcode|install|allow|grant|accept|agree|"
    r"close|quit|exit|don'?t save|overwrite|replace|shut ?down|restart|yes|ok|confirm|continue)\b",
    re.I,
)
# The same actions in other languages that use the Latin alphabet. Other scripts always ask.
_RISKY_ELSEWHERE = re.compile(
    r"\b(enviar|envía|envie|borrar|eliminar|excluir|apagar|remover|comprar|pagar|publicar|aceptar|aceitar|cerrar|fechar|"
    r"envoyer|supprimer|effacer|acheter|payer|publier|accepter|fermer|valider|"
    r"senden|löschen|entfernen|kaufen|bezahlen|bestellen|veröffentlichen|akzeptieren|schließen|anmelden|bestätigen|"
    r"invia|elimina|cancella|acquista|paga|pubblica|accetta|chiudi|conferma|"
    r"verzenden|verwijderen|kopen|betalen|sluiten|bhejo|hatao|mitao|khareedo)\b",
    re.I,
)
_TERMINALS = {"cmd", "powershell", "powershell_ise", "pwsh", "regedit", "windowsterminal", "conhost", "openconsole", "wezterm-gui", "alacritty", "mintty"}
_TERMINAL_NAMES = re.compile(r"\b(command prompt|powershell|terminal|bash|registry editor|cmd|wsl|ubuntu)\b", re.I)
_ASK_KEYS = {"{ENTER}", "{DELETE}", " "}
# Select all, copy, find, tabs, zoom, undo, back, forward, new tab.
_HARMLESS_KEYS = {"^a", "^c", "^f", "^{TAB}", "^+{TAB}", "^{ADD}", "^{SUBTRACT}", "^z", "%{LEFT}", "%{RIGHT}", "^t"}


def clean(text: str) -> str:
    """Undo lookalike tricks: fullwidth letters, zero-width characters, ids_with_underscores."""
    text = unicodedata.normalize("NFKC", text)
    text = "".join(c for c in text if unicodedata.category(c) != "Cf")
    return re.sub(r"(?<=[a-z])(?=[A-Z])|[_\-]+", " ", text)


def check(step: Step, el: Element | None, app: str) -> tuple[str, str]:
    """Returns (verdict, reason); verdict is "allow", "ask" or "deny"."""
    terminal = app.lower() in _TERMINALS
    if step.kind == "open":
        return ("ask", "opens a command shell or system tool") if _TERMINAL_NAMES.search(step.target) else ("allow", "")
    if step.kind in ("scroll", "again", "wait", "switch"):
        return "allow", ""
    if terminal:
        return "deny", "it would run in a terminal"
    if step.kind == "keys":
        if step.keys in _HARMLESS_KEYS:
            return "allow", ""
        if step.keys in _ASK_KEYS or step.keys[0] in "^%+":
            return "ask", f"{step.target} can send, save, delete or close things"
        return "allow", ""
    if el is None:
        return "deny", "no control was chosen"
    if el.password:
        return "deny", "password fields are left to you"
    if step.kind == "type":
        if _TERMINAL_NAMES.search(clean(f"{el.name} {el.help} {el.autoid}")):
            return "deny", "it looks like a terminal inside another app"
        if "\n" in step.text or "\r" in step.text:
            return "ask", "the text has a line break, which can send it"
        return "allow", ""
    words = clean(f"{el.name} {el.help} {el.autoid}")
    if m := _RISKY.search(words) or _RISKY_ELSEWHERE.search(words):
        return "ask", f'the control says "{m.group()}"'
    if not el.label:
        return "ask", "the control has no name"
    if any(c.isalpha() and not c.isascii() for c in words):
        return "ask", "the name is not in English, so the risk words were not checked"
    return "allow", ""
