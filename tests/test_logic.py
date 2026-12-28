"""Steps, safety and choosing, with no screen and no model."""

import unittest

from deepdive.choose import MIN_CONFIDENCE, NONE, LlamaServer, ModelError, build_question, choose, option_names, shortlist
from deepdive.safety import check
from deepdive.screen import Element
from deepdive.steps import parse, split


def els(*rows):
    return tuple(Element(i, role, name, rect=(0, i * 20, 50, 18)) for i, (role, name) in enumerate(rows, 1))


class FakeModel:
    """Writes the first name containing a word; `first` makes it follow the order of the list instead."""

    def __init__(self, word, p=0.9, first=False, fit=0.9):
        self.word, self.p, self.first, self.fit, self.questions = word, p, first, fit, []

    def fits(self, question):
        return self.fit

    def pick(self, question, names):
        self.questions.append(question)
        return (names[0] if self.first else next(n for n in names if self.word in n)), self.p


class Steps(unittest.TestCase):
    def test_split(self):
        self.assertEqual(split("open notepad and type hello then press enter"), ["open notepad", "type hello", "press enter"])
        self.assertEqual(split('type "save and close; then go" in Notes'), ['type "save and close; then go" in Notes'])
        self.assertEqual(split("click Terms and Conditions"), ["click Terms and Conditions"])
        self.assertEqual(split("type don't worry and press tab"), ["type don't worry", "press tab"])

    def test_parse(self):
        for raw, kind, target, text in [
            ("open Notepad", "open", "Notepad", ""),
            ("open the File menu", "press", "File menu", ""),
            ("click the Save button", "press", "Save button", ""),
            ('type "a in b" into the Title field', "type", "Title field", "a in b"),
            ("type hello in Search", "type", "Search", "hello"),
            ("search for red shoes", "type", "search", "red shoes"),
            ("type hello world", "type", "", "hello world"),
        ]:
            with self.subTest(raw):
                s = parse(raw)
                self.assertEqual((s.kind, s.target, s.text), (kind, target, text))

    def test_keys(self):
        self.assertEqual(parse("press ctrl+s").keys, "^s")
        self.assertEqual(parse("press Enter").keys, "{ENTER}")
        self.assertEqual(parse("press Save").kind, "press")
        self.assertEqual(parse("press win+r").kind, "press")
        self.assertEqual(parse("scroll down 5").notches, -5)


class Safety(unittest.TestCase):
    def verdict(self, raw, el=None, app="notepad"):
        return check(parse(raw), el, app)[0]

    def test_verdicts(self):
        b = lambda **k: Element(1, "button", **{"name": "", **k})
        self.assertEqual(self.verdict("click x", b(name="Bold")), "allow")
        for bad in (b(name="Send"), b(name="Ｓｅｎｄ"), b(name="Se\u200bnd"), b(autoid="btnDeleteAll"), b(autoid="send_button"),
                    b(), b(name="Отправить"), b(name="OK"), b(name="Close")):  # fmt: skip
            with self.subTest(repr(bad.name or bad.autoid)):
                self.assertEqual(self.verdict("click x", bad), "ask")
        self.assertEqual(self.verdict("type hi", Element(1, "field", "Pw", password=True)), "deny")
        self.assertEqual(self.verdict("type hi", Element(1, "field", "x"), app="WindowsTerminal"), "deny")
        self.assertEqual(self.verdict("type hi", Element(1, "field", "Terminal 1, pwsh"), app="Code"), "deny")
        self.assertEqual(self.verdict("press tab", app="powershell"), "deny")
        self.assertEqual(self.verdict("press enter"), "ask")
        self.assertEqual(self.verdict("press down"), "allow")
        self.assertEqual(self.verdict("press ctrl+a"), "allow")
        self.assertEqual(self.verdict("press ctrl+w"), "ask")
        self.assertEqual(self.verdict("open Windows PowerShell"), "ask")
        self.assertEqual(self.verdict("open Paint"), "allow")


class Choosing(unittest.TestCase):
    screen = els(("button", "Save"), ("button", "Save As"), ("checkbox", "Dark theme"), ("field", "Title"), ("field", "Search"),
                 ("button", "Italic (Ctrl+I)"), ("menuitem", "View"))

    def test_words_settle_it_without_a_model(self):
        for raw, name in [("click Save", "Save"), ("click the save as button", "Save As"), ("type hi in Title", "Title"),
                          ("search for cats", "Search"), ("click Italic", "Italic (Ctrl+I)"), ("open the View menu", "View")]:  # fmt: skip
            with self.subTest(raw):
                pick = choose(parse(raw), "App", self.screen, None)
                self.assertEqual((pick.element.name, pick.how), (name, "exact"))

    def test_model_is_asked_when_words_do_not(self):
        with self.assertRaises(ModelError):
            choose(parse("make the background black"), "App", self.screen, None)
        m = FakeModel("Dark theme")
        self.assertEqual(choose(parse("make the background black"), "App", self.screen, m).element.name, "Dark theme")
        self.assertEqual(len(m.questions), 2)

    def test_answer_that_follows_the_order_is_not_trusted(self):
        pick = choose(parse("make the background black"), "App", self.screen, FakeModel("", first=True))
        self.assertLess(pick.confidence, 0.5)

    def test_poor_fit_overrules_a_confident_pick(self):
        pick = choose(parse("order a pizza"), "App", self.screen, FakeModel("Save", fit=0.1))
        self.assertLess(pick.confidence, MIN_CONFIDENCE)

    def test_every_option_gets_its_own_name(self):
        rows = els(("button", "Save"), ("menuitem", "Save"), ("item", 'say "hi"'), ("item", "none of these"), ("item", "x"), ("item", "x"))
        names = option_names(list(rows))
        self.assertEqual(len(set(names)), len(names))
        self.assertNotIn(NONE, names)
        self.assertFalse([n for n in names if '"' in n])

    def test_none_of_these(self):
        self.assertIsNone(choose(parse("order a pizza"), "App", self.screen, FakeModel("none of these")).element)

    def test_ambiguous_name_goes_to_model(self):
        two = els(("button", "Save"), ("menuitem", "Save"))
        self.assertEqual(choose(parse("click Save"), "App", two, FakeModel("menuitem")).how, "model")
        self.assertEqual(choose(parse("click Save button"), "App", two, None).element.role, "button")

    def test_shortlist_keeps_the_right_one(self):
        many = els(*[("item", f"Row {i}") for i in range(300)], ("button", "Export to PDF"))
        step = parse("export this as a pdf")
        top = shortlist(step, list(many))
        self.assertEqual((top[0].name, len(top)), ("Export to PDF", 20))
        self.assertLess(len(build_question(step, "App", option_names(top))), 1500)

    def test_server_must_be_local(self):
        LlamaServer("http://127.0.0.1:9931")
        for url in ("http://example.com:9931", "http://127.0.0.1.example.com", "http://127.0.0.1@example.com"):
            with self.subTest(url), self.assertRaises(ModelError):
                LlamaServer(url)


if __name__ == "__main__":
    unittest.main()
