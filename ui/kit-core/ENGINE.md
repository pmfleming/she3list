# The keyboard and field engine, in plain language

What `kit.js` does, rule by rule, and where each rule comes from. The crate ports these rules, except in the twelve places that section 14 names. Names in backticks are functions in `kit/kit.js` unless a document is named; "DESIGN" is `DESIGN.md` and "STATE" is `STATE.md` in the same design folder.

Each rule has an identifier. The contracts on the code use the same subject names; `SPECS.md` is their index.

## 1. Words used here

| Word | Meaning |
|---|---|
| Panel | One surface: a list on the left, a page on the right, a status bar under the list. A *stand-alone* panel has no list. |
| State | One drawing of a panel ("main", "settings", "nothing found"). The panel supplies it; the engine moves between them. |
| Row | One thing in the list. Exactly one is the *selected* row. |
| Page | The right part. It may have tabs. *Narrow* means the page is folded away. |
| Field | One editable setting on the page or in a question. |
| Question | A dialog over the panel. It traps the keyboard. |
| Command | A button: a sign and a key, never a word. A command that cannot be used *sleeps* and says why. |
| Option | One value of a choice. An option that cannot be chosen sleeps. |
| Reason | Why a command, a field, a tab, an option or the search box cannot be used. The panel gives it with the thing. The engine says the reason of a command, a field and a tab. That of an option and of the search box it only holds, for whoever draws them. |
| Marker | Where the keyboard is: in the search, on a row, or on a field. |
| Browsing, editing | On a field, the marker either rests (browsing) or the field takes the keys (editing). |
| Draft | The value of a field while it is being edited and before it is saved. |
| Service message | What the panel's daemon has to say (looking, old data, stopped). |

## 2. Focus

| ID | Rule | Source |
|---|---|---|
| FOCUS-1 | The marker is in exactly one of three places: search, list, field. | `S.focus`, `paint` |
| FOCUS-2 | Tab and Shift+Tab visit only fields that are drawn, on the open tab, and not off limits. They go round. A field that is being saved is stepped over. Commands and tabs are never stops. | `fields`, `step`; DESIGN "Key model" |
| FOCUS-3 | While a question is open only the question's fields and commands exist for the keyboard. | `scope`, `press` |
| FOCUS-4 | ↓ in the search goes to the first row found. ↑ on the first row returns to the search. ↑ ↓ stop at the ends of the list. | `press` |
| FOCUS-5 | → opens the page, ← closes it; the marker stays in the list. ← or Esc on a field first returns to the list. Esc in the list folds the page away, and with nothing left to fold it goes to the shell, which closes the panel (section 14). | `press`, `fold` |
| FOCUS-6 | Typing a character on a row, or on a field that is only browsed, goes to the search. | `press`, last lines |
| FOCUS-7 | A new drawing puts the marker in the list if it has rows, otherwise on the first field. The settings and a question start on a field; a question's first field is opened for editing. | `show` |
| FOCUS-8 | A command never moves the caret out of the search, unless the search box now sleeps (section 14). | `go`; check "Ctrl A leaves the caret in the search" |
| FOCUS-9 | After a question, the settings or the log, the marker, the open edit, the caret with its direction, and the width come back as they were. | `came`, `grab`, `resume`, `prefs` |
| FOCUS-10 | Tab in the narrow list does not move. It says "Open the page first: →". | `press` |

## 3. Browsing, editing and drafts

| ID | Rule | Source |
|---|---|---|
| EDIT-1 | Enter on a field opens it; the old value is kept aside. A switch has no editing: Enter or Space flips and saves it at once. | `enter`, `flip` |
| EDIT-2 | While editing, Enter saves, Esc puts the old value back, Tab saves and opens the next field. At a wrong value both stay. An old text that nobody typed is not saved (section 14). | `press`, `save`, `drop` |
| EDIT-3 | A field marked as *doing something* (`data-acts`) is dropped by Tab, not saved. Going past it never does it. A panel can say of such a field that Tab keeps its value (section 14). | `press` |
| EDIT-4 | Leaving an open field any other way puts the old value back and, if it had been changed, says "Name unchanged". The owner decided on 2 January 2027 that this stays: only Enter and Tab save an open field, and one that is left by a press elsewhere is given up, on purpose. After a press on a switch the sentence is cleared at once, and only the panel is told (Q1). | `leave` |
| EDIT-5 | At most one field is edited at a time. | `S.edit`, `enter` |
| EDIT-6 | An invalid value is not saved. The field stops being edited, keeps showing the value, and the bar names the rule. The last good value is remembered, so opening the field again and pressing Esc restores it. | `commit`, `data-good` |
| EDIT-7 | While a field's service is busy (`data-wait`), a changed value cannot be saved: Enter and Tab say why and the edit stays open. An unchanged value may be closed. | `save` |
| EDIT-8 | A mixed field (several things with different values) that was not touched is neither saved nor reported. Esc brings the mixed look back. | `commit`, `photo`, `drop` |
| EDIT-9 | An open edit survives a question, the settings, the log, a refresh and any redraw of the same thing: value, caret, chosen part and half-typed state. If its field holds another value by now, Esc gives that one, and an edit that waited and in which nothing was typed shows it (section 14). | `grab`, `resume` |
| EDIT-10 | An open edit is only resumed on the same thing. If the panel now shows another thing, it is not put into that thing's field. | `resume` |
| EDIT-11 | Inside a question the fields are one form: moving between them keeps what was typed, nothing is saved one by one, and Esc cancels all of it. | `leave`, `press` |
| EDIT-12 | An edit left waiting behind the settings or the log and then abandoned is told: "Name unchanged". | `lost`, `prefs` |

## 4. Saving

| ID | Rule | Source |
|---|---|---|
| SAVE-1 | A save is remembered for that thing and that field, reported to the panel, and shown as "Saving" for 450 ms. Then the bar says what was saved. | `commit` |
| SAVE-2 | A second choice made while the first is still being saved is taken. The last one counts and the time starts again. | `ready`, `mem.busy` |
| SAVE-3 | If the panel's service takes one setting after another (`single`), later saves queue behind earlier ones. | `commit` |
| SAVE-4 | A field that only changes the view is remembered but not reported as saved. A field that does something is reported to the panel but not remembered. | `commit`; DESIGN "Writing a fragment" |
| SAVE-5 | If the panel answers a save by opening another state, nothing is called saved. | `commit` (`st===S.state`) |
| SAVE-6 | After a failed save the bar offers Alt R (try again) and Alt Z (drop). If somebody else changed the value, the same keys mean "yours" and "theirs". | `run0`, `voice0` |
| SAVE-7 | Values belong to one thing. Another row never inherits them. | `key`, `ctx` |

## 5. Keys inside each kind of field

| ID | Kind | Keys | Source |
|---|---|---|---|
| FIELD-1 | Switch | Enter or Space flips. | `flip` |
| FIELD-2 | Choice in a row | ← → move between the options that can be chosen and stop at the ends. ↑ ↓ do nothing. | `native` |
| FIELD-3 | Choice in a grid | Also ↑ ↓, by one line. A move that leads nowhere is ignored. | `native` |
| FIELD-4 | Long list | ↑ ↓ only. | `native` |
| FIELD-5 | Slider | All arrows by one step, Shift by five steps or the field's own number, Home and End to the ends. Always inside the limits. | `native`, `put` |
| FIELD-6 | Number | Digits replace the value at first and append afterwards, four characters at most. Backspace takes the last digit; empty is allowed while typing and is invalid. Arrows step inside the limits, Shift by five. Home and End. Typed values may lie outside the limits; they are then invalid. | `native`, `draw` |
| FIELD-7 | Linked pair | ← → move the held mark, ↑ takes the upper mark, ↓ the lower. The other mark is pushed so that the least distance holds. | `native`, `setRange` |
| FIELD-8 | Address with prefix | Five parts. Digits type; after three digits the next part is taken, and a "." or "/" typed right after that is swallowed once. "." goes to the next part, "/" to the prefix. ← → choose a part, ↑ ↓ change it (Shift by ten). Backspace in an empty part goes back one. Parts take 0 to 255, the prefix 0 to 32. | `native`, `draw` |
| FIELD-9 | Text | The text box handles the keys. Opening it selects everything, except in a note of several lines. | `press`, `hold` |
| FIELD-10 | The panel's own | Keys are handed to the panel. | `native`, `mat:key` |

## 6. Questions

| ID | Rule | Source |
|---|---|---|
| ASK-1 | Enter does the act, from any field of the question. Esc cancels. Both always. | `press` |
| ASK-2 | Every other key is kept inside the question. | `press` |
| ASK-3 | Space flips a switch. Shift+Enter starts a new line in a note. Ctrl+Enter also does the act. | `press` |
| ASK-4 | The act is refused while a field in the question is invalid. The marker goes to that field, for an address to the wrong part. | `refuse` |
| ASK-5 | A question can hold Enter back with a reason (`data-firm`). | `press` |
| ASK-6 | For 400 ms after Enter answered a question, another Enter does nothing. Any other key ends that pause. | `calm` |
| ASK-7 | A question opened from the narrow list opens the page and folds it again afterwards. | `show`, `mem.shut` |
| ASK-8 | A countdown goes by itself to where Esc would go. If a countdown stands there too, it starts at the moment the first ran out (section 14). | `count` |

## 7. Commands and the two-press rule

| ID | Rule | Source |
|---|---|---|
| CMD-1 | Alt and a letter runs the command that wears it. Letters are compared without regard to case. An Alt combination nobody wears does nothing and goes nowhere else. | `press`, `byKey` |
| CMD-2 | **Two presses.** In the narrow list, the letter of a command that is only on the folded page does not act. It opens the page and names itself ("Pick several: Alt X"), or says why it sleeps. The second press acts. | `press`; DESIGN "Letters in the narrow panel" |
| CMD-3 | Exceptions: the letter of the primary (what Enter does) and a command marked `data-direct` act at once. | `press` |
| CMD-4 | Commands you can see in the narrow list (the top line, the selected row's own actions) act at once. | `byKey` |
| CMD-5 | Letters of a tab that is not open are silent. | `seen`, `press`; check "a letter of a hidden tab does not open the page" |
| CMD-6 | Ctrl and a letter follows the same two-press rule. | `press` |
| CMD-7 | A sleeping command says why, by key, by Enter and by a press, and does nothing else. | `run0` |
| CMD-8 | F keys and Del run their command. A tab's own F key opens the narrow panel on that tab. Ctrl+Tab goes to the next tab; in the narrow panel it opens the page and names the tab. | `press`, `tab` |
| CMD-9 | A command that opens another state drops an open edit with a word, except when it opens a question: then the edit waits behind it. | `run0`, `hand` |
| CMD-10 | A holding command keeps its position per thing. | `mem.held` |

## 8. The status bar

| ID | Rule | Source |
|---|---|---|
| BAR-1 | One sentence at a time, chosen in this order: why something was refused · the value being typed is wrong · a failed save · saving · what just happened · what the pointer is on · the field the marker is on · the sentence at rest. | `voice0`; DESIGN "The bar speaks in this order" |
| BAR-2 | A countdown shuts out everything else. If it stands in the bar itself, only a refusal may speak before it. | `voice0` (`base2`) |
| BAR-3 | In a question: wrong value · refusal · the switch or choice the marker is on · help · the question's own sentence. Pointing does not replace it. | `voice0` |
| BAR-4 | News that arrives during a question waits until it is answered. | `say`, `later` |
| BAR-5 | A bar that *holds* (something failed or is unknown) puts its own sentence before the help of a field. If it also *runs*, it is not covered by saved messages either. | `voice0`; DESIGN "What the Agenda round added" |
| BAR-6 | A message stands for 2.6 s unless told otherwise. | `say` |
| BAR-7 | A service message stands in every state until it is settled. It replaces a sentence at rest or a count, never a panel's own sentence, and never a countdown. | `lend`, `over0`, `settle` |
| BAR-8 | Looking again (F5) changes only the bar and the wave. Field, draft, caret, search, picks and scroll stay. | `over0` |
| BAR-9 | F5 is always answered, also when the panel says nothing. | `run0` |
| BAR-10 | At the right stand the keys that work now: for a field its keys, after a failure retry and drop. | `voice0` (`way`, `hints`) |
| BAR-11 | One line, always. To fit: narrower letters, then smaller, then the hint "Tab next" goes, then the parts after " · ", then the end of a long name, at last the middle. | `fitBar`; DESIGN "The status bar is words only" |
| BAR-12 | A tab wears a mark while a field on it is invalid or failed. | `marks` |

## 9. The list and the search

| ID | Rule | Source |
|---|---|---|
| FIND-1 | A row is found if every word typed is somewhere in its text or at the beginning of one of its extra words. | `sift` |
| FIND-2 | What the list shows (`only`) and what the panel's settings hide are applied together with the search. | `sift` |
| FIND-3 | With `stays`, the row last acted on remains visible until another is chosen or the search changes. | `sift`, `mem.hold` |
| FIND-4 | If the selected row is hidden, the first visible one is selected. | `sift`, `query` |
| FIND-5 | If nothing is found the panel's "nothing found" state is shown; the next letter or Esc looks again. | `show`, `query` |
| FIND-6 | With `ranked`, the best match is first and always selected: whole name, start of the name, start of a word in it, inside it, elsewhere; things that are `away` come after all others. Equal ones keep their order. | `rank` |
| FIND-7 | Headings count what is shown under them, without helper rows, and disappear when empty. | `sift` |
| FIND-8 | Esc in the search empties it, and only then lets go. The filter "only" goes with a second Esc in the "nothing found" state. | `press`, `run0` |
| FIND-9 | A state marked `any` lays the search to rest; choosing a row ends the search. | `mem.rest`, `pickRow` |

## 10. Settings and the log

| ID | Rule | Source |
|---|---|---|
| SET-1 | Alt+Enter opens the panel's settings from every state but a question. Alt+Enter, Esc or ← closes them. | `prefs`, `press` |
| SET-2 | ↑ ↓ and typing in the settings go on in the list and close them. | `query`, `pickRow` |
| SET-3 | F1 opens the settings on the log, and closes them there. A stand-alone panel has a state of its own for it. | `run0`, `press` |
| SET-4 | The settings open the page also from the narrow list, and fold it again. | `show` |

## 11. The hand

| ID | Rule | Source |
|---|---|---|
| HAND-1 | One gesture is one edit: it opens the field, changes it, and saves on release. | `wire` |
| HAND-2 | Esc during a gesture puts the old value back; the rest of the gesture does nothing. | `drop`, `gesture.dead` |
| HAND-3 | A slider pulled more than 60 px away from its line shows the old value, and letting go there saves nothing. Coming back continues. | `wire`; DESIGN |
| HAND-4 | Touching a panel's own picture without changing it saves nothing. | `wire` |
| HAND-5 | For 80 ms after a gesture a click is ignored. | `spent` |
| HAND-6 | A press on a sleeping button says why. | `wire` |
| HAND-7 | On an uneven ruler the nearest value is taken; of two marks the nearer one, chosen at the first touch. | `wire`, `at` |
| HAND-8 | A gesture ends with its page and with its edit. When another state is drawn, when a question covers the page, or when the field is opened again after its edit was over, the rest of the gesture does nothing. What was in the field stays open behind the other page, and waits for a key. When the same page is drawn anew, the hand goes on. | `gesture.dead`, `end_gesture` |

## 12. Geometry

| ID | Rule | Source |
|---|---|---|
| GEO-1 | The list is 453 px, the open panel 1040 px, 815 high. Only the width changes, and only by → and ←. | `material.css`, `fold`; DESIGN "Sizes" |
| GEO-2 | If the room is narrower than the panel, the whole panel is scaled down, never up. | `fit` |
| GEO-3 | An uneven ruler is a list of (value, percent) stops, straight in between. | `at` |
| GEO-4 | A scroll mark is drawn if the content is more than 2 px longer than its window; at least 24 px long, with 4 px at each end. | `rails` |
| GEO-5 | A long list opens with its choice in the middle, and scrolls just enough to keep it visible with 4 px to spare. | `reels`, `put` |

The three-part widths of Calendar and Storage (853 and 1440) are not in the engine. Those panels do it themselves.

## 13. What the port leaves to its caller

- **Drawing**: marks, rails, gliding selection, tips, icons. The engine says what is so; the view draws it.
- **The text box**: caret movement and character input. The engine is told the new text and the chosen part.
- **Replacing a name in old sentences** (`renamed`). The engine keeps references, not finished sentences, so every sentence is made when it is shown. DESIGN asks for this under "For the QML build".
- **Timers**: the engine is told the time. It never asks for it. Time passes only by `Input::Tick`; before any other input at a later moment the caller sends a tick (`desk::drive` does). `Engine::next_due` says when the next tick matters. While the engine waits for a drawing or an answer its clock stands still: what it does then belongs to the moment of the input it is still busy with.
- **Answers**: after an effect for which `Effect::needs_answer` is true, the engine waits for `Input::Answered`. Until then the panel may send `Input::Act`s of its own. In `kit.js` this is a function call that returns.
- **Drawings**: after `Effect::Show` the engine waits for `Input::Drawn` with the new `View`.
- **Texts**: the core knows sentences as facts (`Say`) and names as numbers (`Label`). `desk::words` makes English of them. Only a search, the names it is compared with, and the text in a text box are real texts in the core, as lists of code points. The caller folds case and accents before it hands them over.
- **A setting that hides rows** (`Act::Rows`), and what each row leads to after the record has changed (`Act::Homes`): the panel says so, the engine cannot see the record.
- **Measuring**: `fit::ways` gives the ways to write a sentence, best first; the caller takes the first that fits.
- **Giving the effects to the panel**: `desk::drive` and `desk::give`. They are in this crate, but outside the core.

**Where the model ends.** The contracts are proved of `src/core`, one input and one answer at a time. `src/desk` is not in the model. It gives a panel all effects of one call in their order, and carries out what the panel asks for only after the panel has heard them all. So a panel can hear that a value is wrong and that the next field was opened before the first of its answers is carried out. What it then asks for about the first field reaches an engine that is further on, and no contract speaks of that. `kit.draft.tab` is for a panel that does nothing before it answers, and `kit.draft.refused` speaks of the function that opens a field, which is what `Act::Edit` calls. That all this fits together when a panel refuses a save is for the tests. The engine keeps the two apart where it can: at a wrong value Tab opens nothing.

## 14. Where the engine departs from `kit.js`

Decided by the owner, the first four on 31 December 2026, the next six on 1 January 2027 and the last two on 2 January 2027. `kit.js` still does the old thing in all twelve. `tests/departures.rs` plays each case.

| Where | `kit.js` | The engine |
|---|---|---|
| **A draft behind the log** (`kit.draft.not_lost`) | A draft waits behind the log, a command leads from the log to a third state, and F1 there opens the log again. What waited is overwritten, and nobody hears of it. | The draft goes on waiting, and comes back when the log is left for a drawing that has its field. An edit that is open at the second F1 is left with a word, as at any other place (EDIT-4). |
| **A search box that falls asleep** (`kit.focus.in_sight`) | A command leads to the same state, which is now drawn with the search box asleep. The marker stays in a search that is not open. | The marker moves to the first thing that can be used: the list if it has rows, or else the first field. |
| **A countdown after a countdown** (`kit.time.cut`) | The second countdown starts when the clock is next heard, so a late clock gives it more time. | It starts at the moment the first one ran out. |
| **Escape in the list** (`kit.focus.escape`) | Escape does nothing there. | Escape always leads one step outwards: out of an edit, out of the search, out of the page, out of the panel. In the list it folds an open page away, and with nothing left to fold it goes to the shell, which closes the panel. A command marked for Escape still has it. |
| **A waiting draft whose field changes** (`kit.draft.waited`) | A draft waits behind the log, the settings or a question. Meanwhile its field gets another value, by news or by a save. The draft comes back, and Escape brings back the value from before all that, which the field no longer holds. | The draft comes back, and Escape gives what the field holds now. |
| **An open edit whose field changes** (`kit.draft.news`) | A new drawing comes under an edit that nothing covers. Escape brings back the value from when the edit began. | The text stays as it is, and Escape gives what the field holds now. |
| **An edit in which nothing was typed** (`kit.draft.untouched`) | It waits behind the log, the settings or a question while its field gets another value. It comes back with the old text, and Enter saves that. | It comes back with what the field holds now. |
| **Enter in an edit in which nothing was typed** (`kit.draft.enter`) | Nothing covers the edit, and its field gets another value. The old text stays in sight, and Enter saves it. | Enter saves nothing. The edit closes, and the field shows what it holds now. |
| **A field that is open already is opened again** (`kit.draft.again`) | By a press on an option, on − or +, or by the panel. What was typed becomes the old value, and Escape gives that. | The edit goes on. What was typed stays typed, and Escape gives what the field holds now. |
| **Tab in a field that does something** (`kit.draft.tab`) | Tab and Shift Tab drop what is in the hand, and the panel hears the same as after Escape. | If the field says so (`Field::tab_keeps`), Tab and Shift Tab save it, as Enter does, and go on. Without that they drop it as before. |
| **Tab at a wrong value** (`kit.draft.tab`) | The value stays in sight as refused, and the next field is opened. Its bar hides the sentence of the rule at once. | Tab and Shift Tab stop there, as Enter does: the field keeps the marker, its edit is over, and the bar names the rule. The next Tab goes on. |
| **A field that leads to another state** (`kit.draft.tab`) | It leads there after Enter and Tab even if nothing was saved: the value was wrong, or the panel opened the field again because it cannot take it. | It leads there only once its value is saved. Otherwise the engine stays in its state, and the marker at the field. |

Two smaller things follow from the first row. A draft never comes back beneath an open question, where nobody could see it: it goes on waiting. And one that comes back into a field that now stands for several values can still be saved.

**News for an open edit.** News are a new value of its field: one that was saved, set by the panel, or drawn. What was typed is kept, and only the value that Escape gives is a new one. What this costs: the older draft is in the field, and Enter saves it over the newer value. It is in sight before Enter is pressed. The contracts are `kit.draft.waited`, `kit.draft.untouched`, `kit.draft.news` and `kit.draft.enter`.

| | Something was typed | Nothing was typed |
|---|---|---|
| The edit waited behind the log, the settings or a question | The text comes back. Escape gives what the field holds now. | The field shows what it holds now. Escape gives the same. |
| Nothing covered the edit | The text stays. Escape gives what the field holds now. | The text stays, for it never changes beneath the caret. Escape gives what the field holds now. Enter does the same and saves nothing. |

- **Typed** means that a key, the text box, the hand or the panel (`Act::Put`) has changed the value since the edit was opened, even if it is the old value again. An edit that was opened on a refused text counts as typed too, for that text was typed earlier. The engine keeps this as one mark, `typed`, and compares no values for it.
- **A known limit**: if the field has come to hold exactly the text that was typed, Escape gives the older value until the next news. The engine cannot tell news from a panel that draws the draft.

What a panel sees and has to do:

- News reach an open edit by every drawing (`Input::Drawn`), by every drawing that is laid over the panel (`Act::Follow`), and by `Act::Set`. What was saved goes before what is drawn. `Engine::edit` has the new value as `before`.
- **Draw in a field what the service holds, not what is being typed.** If the drawing does show a value that is being typed or moved, tell the engine of that value first, with `Act::Put`, and only then lay the drawing over the panel. In the other order the engine takes the drawing for news: Escape then gives the moved value, and the edit counts as unchanged.
- **Set `Field::tab_keeps` on every field that `acts` and holds a value that is set there**, such as a level or a number the service keeps. The panel then hears `Save` after Enter, Tab and Shift Tab, and `Discarded` only if the value is given up. So it need not know which key it was. Leave it out where Enter goes somewhere or starts something: Tab past such a field must do nothing.
- Tab saves nothing that Enter would not. After a wrong value the panel hears `Invalid`, the value stays in sight as refused, and the marker stays there with the edit closed. So if the panel opens the field again, no other field was opened in between. The next Tab goes on. While the field waits for its service (`Field::wait`) the edit stays open, and so does the marker. If the panel cannot take the value, it opens the field again before it answers the save, and the marker stays there. A field that leads to another state (`Field::leads_to`) leads there only after a save that was not refused.
- **To refuse a save, open the field again before you answer it: `Act::Edit`, and nothing else.** The engine keeps the edit that it told you to save until you have answered. So the edit goes on as if nobody had pressed Enter: the value is in the field and counts as typed, and Escape gives what the field held before. News that come in between are heard (`Act::Follow`), and `Act::Set` says what the field holds now. A new drawing ends the remembered edit, and so does a value that is drawn into the field while the marker is elsewhere. Once the save is answered, the new value is what the field holds. Only a field that `acts` can be refused in this way; the engine has kept the value of any other before you hear of it.
- If you open a field that is open already (`Act::Edit`), you hear `Editing` again, and no `DraftLost`: the edit goes on, with what was typed in it.
- When an edit comes back, the panel hears `Editing` for the field, and `Changed` with what the field then shows if it drew another value. Escape tells `Changed` with the new value, then `Discarded`. Enter tells `Save` with the text in the field.
- If nothing was typed and an old text is in sight, Enter and Tab tell the same as Escape: `Changed` with the new value, then `Discarded`, and no `Save`. This is so even while the service is busy or the old text is wrong by now, for there is nothing to save. No `DraftLost` comes, as the panel hears that the edit is over and what the field shows now. Tab then goes on to the next field.
- **When you give a field a value that somebody has typed, open it first**: `Act::Edit`, then `Act::Put`. In the other order the engine believes that nobody typed it, and Enter drops it once news have come.
- If nothing was typed, news came while the old text stayed in sight, and that text then goes or is what the field holds again, the panel first hears `DraftLost` for the field.
- Nobody reads that a field was left "unchanged" if nothing was typed in it.

Two things a panel has to be ready for:

- **One Escape can tell two things about one field: first `DraftLost`, then `Discarded`.** This happens when what was typed stays in the field although the edit is over: the field may not be able to hold the old value any more, or the edit began with a value that had been refused. So what a panel does at each of the two must be safe to do twice, and it must not take for granted that the field shows the old value again. What the field holds now is in `Engine::view`.
- **A build with debug assertions, as every test is, stops at a drawing that gives two fields or two commands the same name.** `desk::drive` looks at every drawing. A build for use does not look, and there the engine takes one for the other.

## 15. Questions

Disagreements between the engine and the written design, and places where the engine does something the design forbids. "Run" means I tried it on the original engine. No scripted check covers a case unless it says so.

| # | What | What the crate does |
|---|---|---|
| Q1 | **A changed draft can be lost without a word.** Edit a number, then click a switch: the draft is gone and "Name unchanged" is never seen, because `flip` clears the message `leave` has just made. DESIGN: "Never throw a draft away without a word." Run: confirmed. | Follows `kit.js` on screen, and reports `DraftLost` to the panel. |
| Q2 | **A refused value disappears.** Type 99 where 60 is the most, press Enter (refused, the 99 stays), go to another row and back: the old value stands there and nothing was said. Run: confirmed. | As Q1. |
| Q3 | An open edit that cannot be resumed because the panel now shows another thing is dropped silently when the panel itself caused the change (`show`). | As Q1. |
| Q4 | Esc with the caret in an empty search is passed on to the shell. STATE records a wish for the real build: close the page first, then the panel. The drawings do not do it. Run: confirmed. | In the search it follows `kit.js`: the key is handed to the shell. In the list it is decided; see section 14. |
| Q5 | Shift on a number field. DESIGN says `data-big` sets it "on a slider or number"; `native` reads it only for sliders. One drawn number field sets it (to 60) and has no effect. | Follows `kit.js`. |
| Q6 | A number field takes four characters at most, whatever its limit. A field going above 9999 cannot be typed into fully. | Follows `kit.js`. |
| Q7 | Backspace on a one-digit negative number leaves "-", which the engine takes for valid, because it compares "not a number" with the limits. No drawn field has a negative limit. | The field is empty and therefore invalid. |
| Q8 | Tab in the search goes to the list when it has rows, not to a field. The key table in DESIGN does not mention it. Run: confirmed. | Follows `kit.js`. |
| Q9 | DESIGN's order of the bar does not name refusals, or holding bars. `kit.js` puts refusals first. | Follows `kit.js`. |
| Q10 | A panel can fold its page while a field on it is being edited, open a field that is out of sight, or change the tab under an open question. The marker is then out of sight and keys still change the field. The random checks of round 19 call this a fault. Run: confirmed. | Follows `kit.js`. In SPECS only the input of the user is covered by the promise that the marker is in sight. |
| Q11 | The engine looks for a mark `ask` on messages that nothing in the kit ever sets. | Left out. |
| Q12 | A slider pulled away and let go reports "discard" twice. | Reported once. |
| Q13 | A settings change that hides the selected row while the marker is on a field leaves `kit.js` with its marker on "field" and no field. | The marker goes to the list. |
| Q14 | Pressing an option of a choice, or the − or + of a number, that is already open for editing takes the present draft for the old value. Esc then no longer brings back the saved one, and nothing is said. | Decided: the edit goes on, and Escape gives what the field holds now. See section 14. |
| Q15 | Enter while the hand holds a slider saves, and the rest of the gesture goes on changing the value that is shown, although no edit is open. | The rest of the gesture is ignored, also in a picture that the panel reads by itself: no `Dragged` comes any more. |
| Q16 | The marker can land in a search box that is asleep, when a search has closed the settings, or in "nothing found". | It never does. This follows from the decision about the search box (section 14). |
| Q17 | The search never takes the marker from a question by a key or a press, but a panel can cause it. | A question keeps the marker, whoever asks. |
| Q18 | An edit can stay open while the marker is in the search: the button that clears the search pressed during an edit, and a state that opens an edit by itself while the user is searching. Keys then go to the search and the edit hangs. | The edit is left, with a word. |
| Q19 | A panel that switches a tab of the settings takes the marker from an open edit there. A changed value is lost without a word. | As Q1. |
| Q20 | After the settings close, or a row is picked, another row may be chosen at once because the first is hidden. Its drawing covers "Name unchanged" before anybody could read it. The same happens when a command that leads somewhere has a sentence of its own. | As Q1. |
| Q21 | The hand holds a field, Enter saves it, and the field is opened again before the hand lets go. Letting go then saves the new edit, which the hand never touched. After another drawing `kit.js` forgets the gesture, also when it is the same page drawn anew. | The gesture is over with its edit, and letting go saves nothing. Another page ends it too. But the same page that is drawn anew does not (HAND-8). |

In Q7, Q12, Q13, Q14, Q15, Q16, Q17, Q18 and Q21 the crate does something else than `kit.js`. In all others it does the same on the screen.

The owner has decided Q4 for the list, on 31 December 2026, and with it the marker in a sleeping search (Q16), and Q14 on 1 January 2027. The other questions are still with the owner. Most can be judged by trying the gallery.

### Small differences without a rule behind them

- While a panel takes one save after another and the same field is saved twice, `kit.js` ends the look of "queued" at the time of the first save. The crate ends it when the second begins.
- For 80 ms after a gesture the crate, like `kit.js`, takes any press for the browser's own click. It cannot tell a new one.
- With Ctrl+Shift+Tab and no open tab, both go to the last but one.
- `kit.js` compares distances on an uneven ruler with floating-point numbers. The crate uses whole millionths of a percent. On five made-up rulers and 28,770 points they chose differently in 102 cases, always between two values that are equally near.
- Widths of letters are whole percentages, where `kit.js` has the same numbers as decimals.
- The field in which a word must be typed before a dangerous command wakes (`guard`, `data-word`) has no counterpart in the crate. No panel and no check in the design uses it. A panel that wants it can listen to `Changed` and answer with `Act::Sleep`. In `kit.js` such a field is also opened without choosing its text; that part would be missing.
- `nolog` only leaves the log button out of a bar. In the crate the panel simply does not list that command.
- STATE.md says `test3.js` has 44 checks. It prints 45.
