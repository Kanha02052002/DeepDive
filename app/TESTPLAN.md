# What data cannot test

For a person at the computer. "Auto" names an existing automatic test that covers it; "part" means only the logic
behind it. `ui/tests/live.rs` and the device paths do not run by themselves.

Behaviour with a request and a made-up window is in `crates/brain/tests/cases.jsonl` (`cargo test --release -p
deepdive-brain --test cases`). Voice wording is in `crates/voice/tests/said.jsonl`: one object per line, `kind`
"written" (`heard`, `names`, `apps` -> `expect`, a string or a list of acceptable ones) or "after_name" (`heard`,
`name` -> `expect`, the rest of the sentence, or null for "must not wake").

## Microphone and speech

| # | Steps | Expected | Auto |
|---|---|---|---|
| M1 | Unplug every microphone, press the microphone button | "No microphone is connected"; nothing else changes | none |
| M2 | Mute the microphone (key or Windows), speak | "I did not catch that"; no action | part: `silence_is_not_a_request` |
| M3 | Start a long sentence, unplug half-way | Says it was unplugged or changed; nothing is run | none |
| M4 | Let another program take the microphone for itself, then press | Says it cannot open it and why; works again afterwards | none |
| M5 | Turn off microphone access for desktop apps in Windows settings | Names the setting to switch on | none |
| M6 | Say "open Notepad" very quietly, then at arm's length | Heard, or put in the box to check; never a different action | part: `quiet_is_raised_and_silence_is_silence` |
| M7 | Play a video or fan noise and say a request | The request, or the box to check; the video's words are not run | none |
| M8 | Talk for 40 seconds with short pauses | Nothing is cut off without saying so; the end is heard | part: `long_talk_is_heard_to_the_end` |
| M9 | Stop for 1 second in the middle of a request | Listening goes on | none |
| M10 | Change the default microphone while idle, then speak | The new one is used | none |
| M11 | Have it talk back and listen for the name at once | It never hears itself | `never_hears_itself` |

## Waking by name

| # | Steps | Expected | Auto |
|---|---|---|---|
| W1 | Say the name, pause, say a request | Listens, then runs it | part: `wakes_at_its_name` |
| W2 | Say name and request in one breath | The request is whole, first word included | part: `wakes_at_its_name` |
| W3 | Leave a film or radio on for an hour | It does not wake; no action | none |
| W4 | Say the name while typing in the box | The typed text is not taken away | `its_name_opens_the_ear_but_takes_nothing_away` |
| W5 | Turn the setting off, say the name | Microphone is shut (Windows' microphone mark is gone) | none |

## Text boxes and the window

| # | Steps | Expected | Auto |
|---|---|---|---|
| T1 | Enter a model name of 80 characters in settings | All of it can be read; the stored value is unchanged | `a_long_name_can_be_read_whole` |
| T2 | Paste three lines into the request box, press Enter | One request, line ends as spaces; nothing runs before Enter | none |
| T3 | Paste 5,000 characters | The box stays usable; scrolls; no freeze | part: `long_text_scrolls_to_its_end` |
| T4 | Set Windows scaling and text size to 200% | Nothing is cut off or off screen | `everything_fits_on_every_screen`, `every_page_fits_its_window` |
| T5 | Resize the settings window to its smallest, then very wide | Every control can be reached | `every_page_fits_its_window` |
| T6 | Change scaling while it is running | Redraws sharp and in place; an open question must be read again | none |

## Every toggle and button

Do each of T7 to T10 for every switch in settings, every button of the island, the tray menu and the mode picker.

| # | Steps | Expected | Auto |
|---|---|---|---|
| T7 | By mouse | Changes once per click; the setting is still so after a restart | none |
| T8 | By keyboard only: Tab, Shift+Tab, Space, Enter, Esc | Each can be reached, the focus is visible, Esc closes | part: `ui/tests/live.rs` (island only, run by hand) |
| T9 | With Narrator | Name, kind and on/off state are read; a question is read at once | part: `ui/tests/live.rs` |
| T10 | With Windows animations off | Same results, no movement, nothing waits for an animation | none |
| T11 | Press Enter or click just as a question appears | It is not approved | `a_question_ignores_answers_until_it_has_been_seen` |

## Looks

| # | Steps | Expected | Auto |
|---|---|---|---|
| L1 | Turn on each high-contrast theme, also while running | All text and outlines visible; buttons can be told apart | none |
| L2 | Dark and light theme | The same | `text_is_readable_on_every_surface_it_sits_on` |

## Several monitors

| # | Steps | Expected | Auto |
|---|---|---|---|
| S1 | Put the target app on a second screen with another scaling | The island follows; the pointer ring sits on the control | part: `points_land_on_the_same_pixel_on_any_layout_of_monitors` |
| S2 | Screen to the left of or above the main one | The same | `points_land_on_the_same_pixel_on_any_layout_of_monitors` |
| S3 | Unplug the screen the island is on | It moves to a screen that is there | none |
| S4 | Turn "follow the screen" off | It stays on the main screen | none |
| S5 | Full-screen video or game in front | It does not take the keyboard or cover controls unasked | none |
