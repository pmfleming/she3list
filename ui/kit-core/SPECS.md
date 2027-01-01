# The contracts of `kit-core`

The contracts are in the code. Each stands as `#[contract(…)]` on the function or type it governs, with its name, its promise in plain words and its formal statement. That is the only place where they are written down, and `tv cards` shows them together with their proofs. What the statements of the engine talk about, such as `Rest` and `Turn`, is defined in `specs/engine.lean`.

This file only adds what does not fit there: which tests try the same promise, how to read the statements, what is not true yet, and what is deliberately not promised. `tests/contracts.rs` checks that the table below names exactly the contracts in the code.

`review-cards.txt` says for every proof and every test, in plain words, what it covers; `review-cards.sh` puts these cards into the ledger.

The rules behind the promises, with their sources in the design, are in `ENGINE.md`.

## How to read the statements

- Names are those of the Rust items. `f x = ok y` is what Aeneas makes of "the call returns `y`": it does not panic, does not overflow, and comes to an end. A statement that says `∃ y, f x = ok y` therefore promises that too.
- **`ReachBy fit p e`**: `e` comes from `Engine::new p` by any number of steps, at any times, with any inputs that satisfy `fit`. **`Reach e`**: the same for some panel and any inputs. No other assumption is made about the panel.
- **`Rest e`**: `Reach e`, and the engine waits for nothing.
- **`Turn draws acts now e i es e'`**: one input together with everything that follows from it, until the engine waits for nothing. `draws` says how the panel may draw a state and `acts` what it may do before it answers. `es` are all effects in their order.
- Some limits on numbers are `2^61` or `2^62`. Rust's numbers end somewhere, and there the code stops at the end instead of failing. The promises about values are made for limits of this size; the promise not to panic is made for all.

## Which test tries which promise

A test can show that a promise is false; it cannot show that it is true.

| Contract | Seen to hold by |
|---|---|
| `kit.step.total` | `a_careless_host_breaks_nothing` |
| `kit.step.not_now` | `a_careless_host_breaks_nothing` |
| `kit.step.when` | `a_careless_host_breaks_nothing` |
| `kit.step.one_question` | `a_careless_host_breaks_nothing` |
| `kit.step.awaits` | `a_careless_host_breaks_nothing` |
| `kit.focus.one` | `the_marker_is_on_one_real_thing` |
| `kit.focus.exists` | `the_marker_is_on_one_real_thing` |
| `kit.focus.edit` | `the_marker_is_on_one_real_thing` |
| `kit.focus.search` | `the_marker_is_on_one_real_thing` |
| `kit.focus.stop` | `tab_goes_to_fields_that_can_be_used` |
| `kit.focus.in_sight` | `the_user_never_loses_the_marker` (the garden has no search box that falls asleep in the same state) |
| `kit.draft.not_lost` | `a_draft_is_never_lost_in_silence` (the garden has no command that leaves the log for a third state) |
| `kit.draft.esc` | `esc_brings_the_old_value_back` |
| `kit.draft.valid` | `no_wrong_value_is_saved` |
| `kit.draft.owner` | `what_is_kept_for_one_thing_stays_with_it` |
| `kit.save.ends` | `every_save_comes_to_an_end` |
| `kit.save.one_by_one` | `every_save_comes_to_an_end` |
| `kit.save.waits` | `every_save_comes_to_an_end` |
| `kit.time.cut` | `time_can_be_cut_anywhere` (the garden has no question whose countdown leads to another countdown) |
| `kit.command.asleep` | `commands_run_only_when_they_may` |
| `kit.command.question` | `commands_run_only_when_they_may` |
| `kit.command.two_presses` | `commands_run_only_when_they_may` |
| `kit.bar.refusal_first` | `a_refusal_is_said_first` |
| `kit.bar.order` | the scripted checks and the replay |
| `kit.find.shown` | `the_search` and the replay |
| `kit.find.sift` | the replay |
| `kit.find.rank` | `a_ranking_only_reorders` |
| `kit.field.slider` | `values_stay_inside_their_limits` |
| `kit.field.choice` | `values_stay_inside_their_limits` |
| `kit.field.pair` | `a_pair_always_fits` |
| `kit.field.typed` | `numbers_are_typed_digit_by_digit` |
| `kit.field.address` | `values_stay_inside_their_limits`, `an_address_is_typed_part_by_part` |
| `kit.ruler.clamp` | `rulers_place_and_find_values` |
| `kit.ruler.forward` | `a_ruler_never_turns_back` |
| `kit.ruler.nearest` | `a_ruler_never_turns_back` |
| `kit.ruler.even` | `a_ruler_never_turns_back` |
| `kit.layout.width` | `panels_and_lists_have_their_sizes` |
| `kit.layout.scale` | `what_is_drawn_stays_inside` |
| `kit.layout.scroll_mark` | `what_is_drawn_stays_inside` |
| `kit.layout.in_view` | `what_is_drawn_stays_inside` |
| `kit.fit.ways` | `there_is_always_a_way_to_write_it`, `a_sentence_gets_shorter_step_by_step` |
| `kit.stack.lifo` | a helper: only its proof |
| `kit.plain.around` | a helper: only its proof |
| `kit.plain.place_in` | a helper: only its proof |
| `kit.plain.alike` | a helper: only its proof |
| `kit.text.same` | a helper: only its proof |
| `kit.clock.take_out` | a helper: only its proof |
| `kit.value.eq` | a helper: only its proof |

## Three promises the code does not keep

These contracts are in the code as they were meant, and are not proved, because there is a case in which the engine breaks them. The tests on made-up cases do not reach these cases; `tests/counterexamples.rs` plays each one.

| Contract | The case |
|---|---|
| `kit.draft.not_lost` | A panel of its own (no settings) with a log. A field is edited and changed. F1 opens the log, and the draft waits behind it. A command in the log leads to a third state. There F1 opens the log again: what waited behind the first log is overwritten, and neither the bar nor the panel hears of it. |
| `kit.focus.in_sight` | A state that starts in the search, with the marker there. A command leads to the same state, and the panel now draws the search box asleep. The marker stays in a search that is not open. |
| `kit.time.cut` | A question counts down one second and then leads to another question that counts down a hundred. If the clock goes to 3 s in one piece, the second question has 100 s left. If it goes to 1.5 s first and then to 3 s, it has 99 s left. The second countdown starts at the time of the drawing, and that is the end of the piece, not the moment the first one ran out. |

### What the owner decided (31 December 2026)

In all three the engine changes and the contract stays as it is written. Until the
engine is changed and the proofs are run again, the three stay unproved.

| Contract | Decision |
|---|---|
| `kit.draft.not_lost` | A second F1 does not overwrite what already waits behind the log. The draft is still there when the log is left. |
| `kit.focus.in_sight` | When the search box goes to sleep, the marker moves to the first thing that can be used, as it does when any other field goes to sleep. |
| `kit.time.cut` | A countdown that follows another starts at the moment the first one ran out, however the clock's steps arrive. |

## What is deliberately not promised

- **That the marker stays in sight whatever the panel does.** A panel can fold its page or open a field nobody sees (question 10 in `ENGINE.md`).
- **That every lost draft is told to the user.** The original loses some without a word (questions 1, 2, 3, 14, 19, 20). The crate follows it on the screen, so the promise only says that the panel is told. If the owner decides that the user must see a word each time, `kit.draft.not_lost` becomes stronger by leaving out `DraftLost`.
- **That a `Turn` always ends.** One step always does. But a panel may answer every drawing with another request, for ever.
- **What a sentence looks like.** `desk::words` is outside the core.
- **That what sleeps has a reason.** `asleep` and `why` are two parts of the data, and no promise joins them. `ui/frame` draws both and holds the panels to it.
- **That a refusing panel is obeyed.** `Act::Put` and `Act::Set` may put a value into a field that the field itself calls wrong; then the bar says so.

## What the translator makes of the core

The core was shaped to what Charon and Aeneas accept, as measured on this machine. On 31 December 2026 the whole core went through in one run of about eight minutes: 20,704 lines of Lean, no errors, and Lean 4.38.0-rc2 accepts the file. That showed that the core can be reasoned about.

```
charon cargo --preset=aeneas --start-from kit_core::core --dest-file k.llbc -- --no-default-features
aeneas -backend lean -warnings-as-errors -namespace kit_core -dest lean k.llbc
```

Rules the code keeps for this, so that nobody undoes them while tidying up:

| Rule | Reason |
|---|---|
| The core derives only the `Clone`, `Copy` and `==` it uses itself. Everything else is derived for the feature `desk` only. | Deriving `==` for the large types made the translation take many times longer. |
| No `Option == Option`, `Option::clone`, `Vec::pop`, `Vec::remove`, `first`, `saturating_mul`, `?`, `map`. `plain.rs` has them written out. | There is no Lean model for them. |
| Texts are lists of code points, not `char` or `String`. | There is no model for comparing or copying a `char`, and letters outside ASCII are refused. |
| No `let x = if … else …` or `match` while something is borrowed from `self`. The choice goes into a small method. | Aeneas stops with "Could not match the contexts". |
| A loop that changes the engine calls one method and does nothing else to it, and its condition reads no part of the engine. | Otherwise the loop's result comes out as a long list of its parts, and the Lean does not compile. |
| No long function with many exits one after another. | The work grows steeply with each. The key handler took over 11 GB before it was split. |
| No method is called `done`. A `!flag` inside `Some` goes through `plain::opposite`. | The name clashes with one of Lean's; the negation comes out as a proposition. |

Nothing in the core needs a model written by hand. One line without a model is left in the output, `!=` on two `bool`s. It comes along with `==` on `bool` and is called nowhere.

The proofs are not here but in the proof repository, in the folder `KitCore`. Since they were made, `Choice` and `SearchBox` have each got a part `why`. No function reads it, but the types are others now, so the proofs have to be checked again.
