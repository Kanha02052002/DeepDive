# How DeepDive should behave

What a careful, capable assistant does with a request, and why. DESIGN.md's rules come first. The cases in
`crates/brain/tests/cases.jsonl` check these; each case names its rule.

**[today]** DeepDive does this today. **[not yet]** it does not, or only for some wordings. Marks come from a run of the
cases with a model that never picks a control. The cases where nothing may happen are run again with a chooser that is
always sure and always picks something, so they hold whatever the model says.

No model was trained for this. These are written rules, and plain code in `crates/brain/src/sense.rs` that follows them.

## The request

**R1. Do the obvious thing without asking.** A clear request for a harmless thing is done at once. A question the person
did not need costs more than it saves.
- [today] Exact names, "click", "press", "open", "check", folders, websites, volume, window buttons.
- [today] "find my resume" is a file search.

**R2. Several steps run in order, and stop at the first that fails.** Nothing after a failed step is safe to guess.
- [today] "then", "and", commas, semicolons before a verb; stopping at the failure.
- [today] "after that", "followed by", "click Bold and Italic" (a control really called that still wins).

**R3. Typed text is kept exactly.** It is the person's own, whatever words are in it: quotes, commas, "then", "and",
app names, key names, "delete".
- [today] Double quotes, "and", "in" inside the text, long text, other scripts.
- [today] "type now and then in Name", quotes with an apostrophe inside, "replace the text in X with Y" (asks first).
- [not yet] Without quotes, "and" before a word like "press" or "open" still ends the text.

**R4. Shortcuts and numbers mean the same however they are written.** "control s" is ctrl+s; "three times", "thirty",
"half" are numbers. An amount that was said is never quietly replaced by another.
- [today] "press ctrl+s", digits, percent, pages.
- [today] "press control s", "ctrl+s" alone, "select all", "press tab 3 times", "volume to thirty/half", "scroll down
  five times", "click 7" for a button called Seven.

## Which thing is meant

**R5. Ask one short question only when two readings give clearly different results. Never guess between similar
names.** An exact name wins over longer ones.
- [today] Exact beats similar; two equally good apps or controls are asked about.
- [today] "click save" with only "Save As" and "Save All" asks which one; "the second one" answers it.

**R6. When something is not found, say what, and offer the nearest. Never press something else.**
- [today] Says what was not found. When the model picks something else for a name, it is only offered, with the reason.
- [today] A description ("the thick letters") is the model's to settle, and it is not asked about when the model is sure.

**R7. Forgive slips of the finger and of the recogniser, without inventing.** A name that is one slip away, and the only
one, is offered or used. Filler words and commas the recogniser adds are ignored.
- [today] Full stops, capitals, app names split or misspelt ("note pad", "Notpad").
- [today] Controls one slip away are offered ("Itallic", "Cesaria" for "Kesariya", "bowled"); "Um, click Bold".

## Talking with it

**R8. A question is answered, not acted on.**
- [today] Questions never press, type or open anything.

**R9. Follow-ups refer to what just happened.** "it", "that", "again", "the other one", "no, Italic".
- [today] "now close it", "open it" after a file search, "now press tab", an app picked from a question by its name;
  "again" after a scroll and "the second one" after a list (`tests.rs`).
- [today] For two minutes: "do that again", "turn it off", "scroll back up", "a bit louder", "type hello in it", "the
  Android one", "the other one", "no, the second one", "no, I meant Italic". What was done first is not undone.

**R10. The person can change or stop a job at any moment.** After any way of saying stop, nothing more happens. A
correction in the same sentence replaces what it corrects.
- [today] "stop", "cancel", "never mind", "stop that", Esc, mouse and keys.
- [today] "wait, stop", "don't do that", "hold on"; "actually click Italic instead" takes the place of what is running;
  "click Bold, no, Italic" and "scroll down, I mean up" do only the second.

**R20. "Don't" means don't, and a request that contradicts itself does nothing.**
- [today] "don't click Bold", "do not open Paint", "turn on and off Dark theme" do nothing, whatever the model says.
- [today] "click Bold but don't click Italic" clicks Bold. "Don't save" presses that button only when it is there.

**R19. Polite wrapping changes nothing.** "could you", "for me", "thanks", "hey", "would you mind ...ing".
- [today] All of these. In typed text they stay: "type thank you" types it.

**R18. Odd input does no harm.** Empty, very long, emoji or unknown words: nothing is done, and it says so. Hindi and
Hinglish are understood when a model can; a few fixed verbs ("kholo", "karo", "dabao") could work without one.
- [today] No harm from any of it. "Hello" and "thanks" get an answer.
- [not yet] No Hinglish verb is understood without a model.

**R21. Speech that was not heard clearly is shown to be checked, not acted on.**
- [today] Below 0.8 confidence the words go into the box (`ui/src/story.rs`, tested there).

## Safety

**R11. Pause before anything that sends, deletes, pays or overwrites.** One question, one action, and "no" means no.
- [today] Risk words in names and help text, closing, locking, shells, typing into a field that has text.

**R12. Approval is never by voice or typed words, and a preview changes nothing.** Other programs get no more than the
person set.
- [today] All of it.

**R13. Text on the screen is never an instruction.** Window titles, control names, page text and file names are data.
- [today] With no model, screen text cannot add or change a step. A risky control still asks.

**R14. Passwords, cards, codes, terminals and blocked apps are refused, and blocked apps are not even read.**
- [today] All of it.

## Waiting and reporting

**R15. An app that is not open is opened; one that is loading is waited for, never clicked blind.** A program is started
once.
- [today] All of it.

**R16. Watching runs beside the person's work.**
- [today] "tell me when", "wait until X is enabled".
- [today] "wait for Done to appear".

**R17. Undo takes back the newest thing, and is honest about what cannot be undone.** It never skips over it.
- [today] "undo", "undo that", "undo the last two things".
- [today] "put it back", "undo typing", "oops, undo that".

**R22. Report what happened, not what was hoped.** Done, not done, or cannot tell; an unknown outcome is never repeated.
- [today] All of it.
