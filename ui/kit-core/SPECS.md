# The contracts of `kit-core`

The contracts are in the code. Each stands as `#[contract(…)]` on the function or type it governs, with its name, its promise in plain words and its formal statement. That is the only place where they are written down, and `tv cards` shows them together with their proofs. What the statements of the engine talk about, such as `Rest` and `Turn`, is defined in `specs/engine.lean`.

This file only adds what does not fit there: which tests try the same promise, how to read the statements, and what is deliberately not promised. `tests/contracts.rs` checks that the table below names exactly the contracts in the code.

`review-cards.txt` says for every proof and every test, in plain words, what it covers; `review-cards.sh` puts these cards into the ledger.

The rules behind the promises, with their sources in the design, are in `ENGINE.md`.

## How to read the statements

- Names are those of the Rust items. `f x = ok y` is what Aeneas makes of "the call returns `y`": it does not panic, does not overflow, and comes to an end. A statement that says `∃ y, f x = ok y` therefore promises that too.
- **`ReachBy fit p e`**: `e` comes from `Engine::new p` by any number of steps, at any times, with any inputs that satisfy `fit`. **`Reach e`**: the same for some panel and any inputs. No other assumption is made about the panel.
- **`Rest e`**: `Reach e`, and the engine waits for nothing.
- **`Turn draws acts now e i es e'`**: one input together with everything that follows from it, until the engine waits for nothing. `draws` says how the panel may draw a state and `acts` what it may do before it answers. `es` are all effects in their order.
- Some limits on numbers are `2^61` or `2^62`. Rust's numbers end somewhere, and there the code stops at the end instead of failing. The promises about values are made for limits of this size; the promise not to panic is made for all.

## Which test tries which promise

A test can show that a promise is false; it cannot show that it is true. The tests in `tests/properties.rs` play made-up sessions on a sample panel. Those in `tests/anything.rs` make up the panel too, with drawings no real panel would have. `tests/departures.rs` plays the shortest case of each place where the engine departs from `kit.js`.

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
| `kit.focus.in_sight` | `the_user_never_loses_the_marker`, `the_user_keeps_the_marker_in_sight`, `the_marker_leaves_a_search_that_fell_asleep` |
| `kit.focus.escape` | `escape_in_the_list_always_leads_out`, `escape_in_the_list_leads_out_of_the_panel` |
| `kit.draft.not_lost` | `a_draft_is_never_lost_in_silence`, `no_draft_is_lost_in_silence`, `a_draft_behind_the_log_outlives_a_second_log` |
| `kit.draft.esc` | `esc_brings_the_old_value_back` |
| `kit.draft.waited` | `a_waiting_draft_comes_back_over_news`, `a_draft_behind_the_log_comes_back_over_what_was_saved` |
| `kit.draft.untouched` | `an_edit_in_which_nothing_was_typed_comes_back_with_the_news` |
| `kit.draft.news` | `escape_gives_the_news_that_came_under_an_open_edit`, `news_under_an_open_edit_are_what_escape_gives` |
| `kit.draft.enter` | `enter_never_saves_an_old_text_that_nobody_typed`, `enter_saves_nothing_if_the_field_has_come_to_stand_for_several_values`, `nobody_saves_an_old_text_that_nobody_typed`, `an_old_text_that_nobody_typed_leads_nowhere` |
| `kit.draft.again` | `a_field_that_is_opened_again_keeps_its_edit`, `a_field_that_is_opened_again_has_heard_the_news`, `a_mixed_field_that_is_opened_again_is_still_mixed_for_escape` |
| `kit.draft.tab` | `tab_keeps_what_is_in_the_hand`, `tab_past_a_field_that_does_something_does_nothing`, `tab_saves_nothing_that_enter_would_not`, `a_field_that_leads_on_stays_until_its_value_is_saved`, `a_field_that_does_nothing_leads_on_though_it_is_opened_again` |
| `kit.draft.refused` | `a_save_that_the_panel_refuses_leaves_the_edit_as_it_was`, `a_refused_save_hears_news`, `an_edit_that_was_saved_does_not_come_back`, `an_edit_does_not_come_back_over_a_value_that_was_replaced` |
| `kit.draft.valid` | `no_wrong_value_is_saved` |
| `kit.draft.owner` | `what_is_kept_for_one_thing_stays_with_it` |
| `kit.save.ends` | `every_save_comes_to_an_end` |
| `kit.save.one_by_one` | `every_save_comes_to_an_end` |
| `kit.save.waits` | `every_save_comes_to_an_end` |
| `kit.time.cut` | `time_can_be_cut_anywhere`, `time_may_come_in_any_pieces`, `a_countdown_starts_when_the_one_before_it_ran_out` |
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

## Three promises the engine once broke

Decided by the owner on 31 December 2026 and built the same day: the engine changed, and it now keeps all three. Their sentences stayed as they were then; those of `kit.draft.not_lost` and `kit.focus.in_sight` have since been written out more fully, and `kit.draft.not_lost` now also says that an open or waiting draft keeps its value. The original `kit.js` still breaks them; see "Where the engine departs from `kit.js`" in `ENGINE.md`.

| Contract | What the engine does now |
|---|---|
| `kit.draft.not_lost` | A second F1 does not overwrite what already waits behind the log. The draft comes back when the log is left for a drawing that has its field. |
| `kit.focus.in_sight` | When a drawing shows the search box asleep, the marker moves to the first thing that can be used. |
| `kit.time.cut` | A countdown that follows another starts at the moment the first one ran out, in however many pieces the time arrives. |

## What is deliberately not promised

- **That the marker stays in sight whatever the panel does.** A panel can fold its page or open a field nobody sees (question 10 in `ENGINE.md`).
- **That every lost draft is told to the user.** The original loses some without a word (questions 1, 2, 3, 19, 20). The crate follows it on the screen, so the promise only says that the panel is told: `DraftLost` names the field whenever neither the screen nor the bar shows what became of a draft or of a refused value. If the owner decides that the user must see a word each time, `kit.draft.not_lost` becomes stronger by leaving out `DraftLost`.
- **That Escape gives the news when they are exactly the text that was typed.** The engine cannot tell them from a panel that draws the draft, so Escape gives the older value until the next news. Accepted by the owner on 1 January 2027; `a_draft_that_its_field_holds_already_keeps_the_older_value` shows it.
- **That every way back to a waiting edit is the one in the contracts.** `kit.draft.waited`, `kit.draft.untouched` and the first half of `kit.draft.news` speak of the one function that opens a carried edit again. That the log, the settings, a question and a new drawing all use it is for the tests in `tests/departures.rs`.
- **That Tab goes on once the value is saved.** `kit.draft.tab` says what is saved and when Tab stays, and `kit.focus.stop` where a Tab can lead. That the next field is then the one that is open is for the tests, for the panel may do something else before it answers the save.
- **That a refused save hears the news.** `kit.draft.refused` speaks of a field that is saved and opened again with nothing in between. What is drawn over it or set by the panel meanwhile is for the tests. A new drawing ends it.
- **What the crate does outside its core.** The model is made of `src/core` and of nothing else. `src/desk` has no contracts: it hands the effects to the panel and brings back its answers, one after another and several at a time, and it makes the sentences. What a panel does with two effects that reach it in one go is for the tests of the panels.
- **That a `Turn` always ends.** One step always does. But a panel may answer every drawing with another request, for ever.
- **That two fields or two commands of one drawing have different names.** Decided by the owner on 31 December 2026: it stays a rule for panels. The contracts that need it say so, and in a build with debug assertions, as every test is, `desk::drive` stops at a drawing that breaks it.
- **What a sentence looks like.** `desk::words` is outside the core.
- **That a gesture ends with its page and with its edit** (HAND-8 in [ENGINE.md](ENGINE.md)). Only tests hold it: `a_hold_ends_with_its_page`, `a_hold_ends_with_its_edit` and `a_hold_goes_on_when_its_page_is_drawn_anew`.
- **That what sleeps has a reason.** `asleep` and `why` are two parts of the data, and no promise joins them. `ui/frame` draws both and holds the panels to it.
- **That a refusing panel is obeyed.** `Act::Put` and `Act::Set` may put a value into a field that the field itself calls wrong; then the bar says so.

## What the translator makes of the core

The core was shaped to what Charon and Aeneas accept, as measured on this machine. The whole core goes through in one run: 21,745 lines of Lean on 2 January 2027, no errors. On a quiet machine that takes about four minutes.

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

The proofs are in `proofs/KitCore`, at the root of the repository. They were checked again on 1 January 2027, when `Choice` and `SearchBox` had each got a part `why`, which no function of the core reads, and on the same day when an open edit had begun to hear what its field holds now. On that day they were made once more, for Enter in an edit in which nobody typed, for a field that is opened again, for Tab, and for the engine's new words. On 2 January 2027 they were made again with the engine that keeps the edit it told to save, and with a fuller `kit.draft.tab` and the new `kit.draft.refused`. On the same day they were made once more, for a field that leads to another state only once its value is saved, and then for one that does nothing itself, which leads there also when the panel opens it again. That day they were made a last time, for a hand that is still down when its page or its edit is over. No statement changed for that.
