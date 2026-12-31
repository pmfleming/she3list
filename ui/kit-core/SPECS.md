# Candidate contracts of `kit-core`

Drafts for the owner to approve. Nothing here is proved yet. Each contract has a name that stays the same, the item it governs, a promise in plain words, and a formal statement meant to become a Lean theorem. The column "Seen to hold by" names the test that tries the same promise on many made-up cases. A test can show that a promise is false; it cannot show that it is true.

The rules behind the promises, with their sources in the design, are in `ENGINE.md`.

## How to read the statements

- Names are those of the Rust items. `f x = ok y` is what Aeneas makes of "the call returns `y`": it does not panic, does not overflow, and comes to an end. A statement that contains `= ok` therefore promises that too.
- `e`, `e'` are engines, `o` is an `Outcome`. **`step e now i = ok (o, e')`** stands for `Engine::handle`.
- **`Reach p e`**: `e` comes from `Engine::new p` by any number of steps with any inputs at any times. No assumption is made about the panel.
- **`Rest e`**: `Reach p e` for some `p`, and `awaits e = Nothing`.
- **`User i`**: `i` is none of `Act`, `Drawn`, `Answered`, `Tick`.
- **`Turn e now i es e'`**: one input together with everything that follows from it. It is `step e now i`, then as many steps as needed in which the caller sends `Drawn v` for a wanted drawing and `Answered` for a wanted answer, with any `Act`s before that answer, until `awaits e' = Nothing`. `es` are all effects in their order. **`Plain`** in front of it means: without any `Act`.
- `marked e` is the field the marker is on: `if e.focus = Field then e.field >>= (e.view.fields[·]?) else none`.
- `|x|` on numbers is the distance from 0. All arithmetic in the statements is on whole numbers without limits.
- **`Small x`**: `|x| < 2^62`. Rust's numbers end somewhere, and there the code stops at the end instead of failing. The promises about values are made for limits of this size; the promise not to panic is made for all.

## 1. Every step

| ID | Governs | Promise | Statement | Seen to hold by |
|---|---|---|---|---|
| `kit.step.total` | `Engine::handle` | Whatever arrives, at whatever time, the engine neither panics nor runs for ever. | `∀ p e now i, Reach p e → ∃ o e', step e now i = ok (o, e')` | `a_careless_host_breaks_nothing` |
| `kit.step.not_now` | `Engine::handle` | An input the engine cannot take now is refused, and nothing changes but the clock. | `∀ e now i o e', Reach p e → step e now i = ok (o, e') → o.handled = NotNow → o.effects = [] ∧ e' = { e with now := max e.now now }` | `a_careless_host_breaks_nothing` |
| `kit.step.when` | `Engine::handle` | It refuses exactly these: anything but a drawing while it waits for one, and anything but an answer or an `Act` while it waits for an answer. | `Reach p e → step e now i = ok (o, e') → (o.handled = NotNow ↔ ((∃ s, awaits e = Drawing s) ∧ ¬∃ v, i = Drawn v) ∨ (awaits e = Answer ∧ i ≠ Answered ∧ ¬∃ a, i = Act a))` | `a_careless_host_breaks_nothing` |
| `kit.step.one_question` | `Engine::handle`, `Effect::needs_answer` | At most one effect of a step needs something from the caller. It is the last one, and the engine then waits for exactly that. | `let ask x := needs_answer x ∨ ∃ s, x = Show s; Reach p e → step e now i = ok (o, e') → (∀ k, k + 1 < len o.effects → ¬ ask o.effects[k]) ∧ (last o.effects = Show s → o.awaits = Drawing s) ∧ (needs_answer (last o.effects) → o.awaits = Answer)` | `a_careless_host_breaks_nothing` |
| `kit.step.awaits` | `Engine::awaits` | What a step reports and what the engine says when asked are the same. | `step e now i = ok (o, e') → o.awaits = awaits e'` | `a_careless_host_breaks_nothing` |

## 2. The marker

| ID | Governs | Promise | Statement | Seen to hold by |
|---|---|---|---|---|
| `kit.focus.one` | `Engine` | The marker is in one place. When it is in the search or in the list, no field is marked and none is edited. | `Rest e → e.focus ≠ Field → e.field = none ∧ e.edit = none` | `the_marker_is_on_one_real_thing` |
| `kit.focus.exists` | `Engine` | A marked field exists, and so does the selected row. | `Rest e → (∀ k, e.field = some k → k < len e.view.fields) ∧ (∀ r, e.selected = some r → ∃ x ∈ e.view.rows, x.id = r)` | `the_marker_is_on_one_real_thing` |
| `kit.focus.edit` | `Engine` | Only a marked field is edited, and never a switch. | `Rest e → e.edit ≠ none → ∃ f, marked e = some f ∧ is_switch f.control = false` | `the_marker_is_on_one_real_thing` |
| `kit.focus.search` | `Engine` | The marker is in the search only if there is one and no question is open. | `Rest e → e.focus = Search → e.view.search ≠ none ∧ asks e = false` | `the_marker_is_on_one_real_thing` |
| `kit.focus.stop` | `Engine::step` | Tab leads to a field that can be seen and used and is not being saved. It leads nowhere only if there is no such field. | `Reach p e → step_to e fwd = ok r → (∀ k, r = some k → is_stop e k ∧ ¬ e.view.fields[k].saving) ∧ (r = none → ∀ k, is_stop e k → e.view.fields[k].saving)` | `tab_goes_to_fields_that_can_be_used` |
| `kit.focus.in_sight` | `Engine::handle` | What the user does never takes the marker out of sight. | `Rest e → User i → in_sight e → asks e = false → Plain Turn e now i es e' → e'.view.start_on = none → ¬ (e'.state ≠ e.state ∧ e'.focus = Search) → in_sight e'` where `in_sight` is: search → `search_open`, list → `¬ asks`, field `k` → `field_seen k`. The exceptions are questions 10 and 16. | `the_user_never_loses_the_marker` |

`Engine::step`, the function that finds the next field, is written `step_to` here, so that it is not taken for `handle`.

## 3. Drafts

| ID | Governs | Promise | Statement | Seen to hold by |
|---|---|---|---|---|
| `kit.draft.not_lost` | `Engine::handle` | A changed draft is never lost in silence. After any input but one that throws it away on purpose, it is still open, waits behind something, is shown as refused, was saved, or the bar says or will say "unchanged", or the panel was told `DraftLost`. | `Rest e → OnPurpose e i = false → draft e = some (id, name, v) → Turn e now i es e' → open e' id ∨ carried e' id ∨ (∃ f ∈ e'.view.fields, f.id = id ∧ f.good ≠ none ∧ value f = v) ∨ (∃ w, Save id w ∈ es) ∨ Invalid id ∈ es ∨ DraftLost id ∈ es ∨ (∃ w ≠ v, Changed id w ∈ es) ∨ told e' name` where `draft e` is an open changed edit outside a question, a carried one, or a refused value; `OnPurpose` is Esc, a slider let go far away, and an `Act` that sets values | `a_draft_is_never_lost_in_silence` |
| `kit.draft.esc` | `Engine::handle` | Esc brings back the value the edit began with, closes the edit, stays where it is, and saves nothing. | `Rest e → asks e = false → e.edit = some d → e.field = some k → plain_key i Escape → Plain Turn e now i es e' → e'.edit = none ∧ e'.state = e.state ∧ value e'.view.fields[k] = (d.mixed or else d.before) ∧ ∀ id v, Save id v ∉ es` | `esc_brings_the_old_value_back` |
| `kit.draft.valid` | `Engine::handle` | What the user does never saves a value the field itself knows to be wrong. | `Rest e → User i → Plain Turn e now i es e' → Save id v ∈ es → ∀ f ∈ e.view.fields, f.id = id → wrong (put f.control v) = false` | `no_wrong_value_is_saved` |
| `kit.draft.owner` | `Memory::keep`, `Memory::value` | A value kept for one thing is never found under another thing or another field. | `keep m o f v = ok m' → value m' o f = ok (some v) ∧ ∀ o' f', (o', f') ≠ (o, f) → value m' o' f' = value m o' f'` | `what_is_kept_for_one_thing_stays_with_it` |

## 4. Saving and time

| ID | Governs | Promise | Statement | Seen to hold by |
|---|---|---|---|---|
| `kit.save.ends` | `Engine::handle` with `Tick` | Nothing that is due is left behind: when time has gone on, every save still on its way ends later. | `Rest e → e.now ≤ now → Turn e now Tick es e' → ∀ b ∈ e'.memory.busy, now < b.until` | `every_save_comes_to_an_end` |
| `kit.save.one_by_one` | `Engine::handle` | If the panel's service takes one save after another, no two overlap. | `Rest e → e.panel.single = true → ∀ i ≠ j, let b := e.memory.busy; b[i].until ≤ b[j].queued_until ∨ b[j].until ≤ b[i].queued_until` | `every_save_comes_to_an_end` |
| `kit.save.waits` | `Engine` | A field is drawn as waiting only while it is also drawn as being saved, unless the panel drew it otherwise. | `Rest e → drawn_quiet e → ∀ f ∈ e.view.fields, f.waits → f.saving` where `drawn_quiet`: no drawing had `saving` or `waits` set | `every_save_comes_to_an_end` |
| `kit.time.cut` | `Engine::handle` with `Tick` | It makes no difference whether time passes in one piece or in two. | `Rest e → e.now ≤ a → a ≤ b → Plain Turn e a Tick es₁ e₁ → Plain Turn e₁ b Tick es₂ e₂ → Plain Turn e b Tick es₃ e₃ → es₃ = es₁ ++ es₂ ∧ e₃ = e₂`, for a caller that draws the same view for the same state in both | `time_can_be_cut_anywhere` |

## 5. Commands

| ID | Governs | Promise | Statement | Seen to hold by |
|---|---|---|---|---|
| `kit.command.asleep` | `Engine::handle` | A command that sleeps is never run by the user. | `Rest e → User i → Plain Turn e now i es e' → Command id on ∈ es → c ∈ e.view.commands → c.id = id → c.asleep = false` | `commands_run_only_when_they_may` |
| `kit.command.question` | `Engine::handle` | While a question is open, no key runs a command that is not in the question. | `Rest e → asks e → i = Key p → Plain Turn e now i es e' → Command id on ∈ es → c ∈ e.view.commands → c.id = id → c.place = Question` | `commands_run_only_when_they_may` |
| `kit.command.two_presses` | `Engine::handle` | In the narrow list, one press of a letter never runs a command that is only on the folded page, unless Enter does the same or the panel marked it as direct. | `Rest e → is_shut e → e.view.has_page → asks e = false → i = Key p → (p.alt ∨ p.ctrl) → p.key = Char l → Plain Turn e now i es e' → Command id on ∈ es → c ∈ e.view.commands → c.id = id → (c.place = Page ∨ ∃ t, c.place = Tab t) → c.primary ∨ c.direct` | `commands_run_only_when_they_may` |

These three take the names of commands in one drawing to be different.

## 6. The bar

| ID | Governs | Promise | Statement | Seen to hold by |
|---|---|---|---|---|
| `kit.bar.refusal_first` | `Engine::line` | Why something was refused is said before everything else. A question first names a wrong value, and a countdown keeps the bar. | `e.word = some w → w.tone = Why → asks e = false → is_counting_aloud e = false → line e = ok l → l.say = w.say` | `a_refusal_is_said_first` |
| `kit.bar.order` | `Engine::line` | Outside questions, countdowns and bars that hold, the bar says the first of these that there is: refusal, wrong value, failed save, saving, news, what the pointer is on, the marked field, the sentence at rest. | `asks e = false → is_counting_aloud e = false → e.view.bar.holds = false → line e = ok l → l.say = first_some [refusal e, says_wrong e, says_failed e, says_saving e, news e, says_pointed e, says_field e] (at_rest e)` | the scripted checks and the replay |

## 7. The list

| ID | Governs | Promise | Statement | Seen to hold by |
|---|---|---|---|---|
| `kit.find.shown` | `find::is_shown` | A row is shown if it is the one to keep, or if it is of the kind asked for, is not hidden by a setting, and every word is somewhere in its text or at the beginning of one of its extra words. | `is_shown r a = ok true ↔ a.keep = some r.id ∨ ((∀ k, a.only = some k → k ∈ r.kinds) ∧ r.allowed ∧ ∀ w ∈ a.words, w <:+: r.text ∨ ∃ x ∈ r.words, w <+: x)` | `the_search` and the replay |
| `kit.find.sift` | `find::sift` | Looking for something only hides and shows rows, and the number is right. | `sift rs a = ok (n, rs') → len rs' = len rs ∧ (∀ k, rs'[k] = { rs[k] with hidden := ¬ is_shown rs[k] a }) ∧ n = count (¬ ·.hidden) rs'` | the replay |
| `kit.find.rank` | `find::rank` | The order is by rank, equal ones in the panel's order, and no row is lost or doubled. | `rank rs ws = ok rs' → rs' ~ rs ∧ Sorted (λ a b, (rank_in a, a.place) ≤ₗₑₓ (rank_in b, b.place)) rs'` | `a_ranking_only_reorders` |

`~` is "is a rearrangement of", `<:+:` "is a piece of", `<+:` "is the beginning of", as in Lean's library.

## 8. Fields

| ID | Governs | Promise | Statement | Seen to hold by |
|---|---|---|---|---|
| `kit.field.slider` | `Control::put`, `Control::key` | A slider never leaves its limits. | `min ≤ max → c' = Slider {value, min, max, …} → (put c v = ok c' ∨ key c k shift fresh = ok (_, c')) → min ≤ value ≤ max` where `c` is a slider with these limits and a value inside them | `values_stay_inside_their_limits` |
| `kit.field.choice` | `Control::put`, `Control::key` | A choice holds nothing, or one of its options. | the same with `chosen = none ∨ ∃ x ∈ options, chosen = some x.id` | `values_stay_inside_their_limits` |
| `kit.field.pair` | `field::moved_pair` | The two marks keep their distance and their limits. The mark in the hand goes where it is asked to, as far as that allows, and the other moves only if it is pushed. | `0 ≤ gap → min ≤ a → a + gap ≤ b → b ≤ max → Small min, max → moved_pair (a, b) m to (min, max) gap = ok (a', b') → min ≤ a' ∧ a' + gap ≤ b' ∧ b' ≤ max ∧ (m = Lower → a' = clamp to min (max - gap) ∧ (b' = b ∨ (b < b' ∧ b' = a' + gap))) ∧ (m = Upper → b' = clamp to (min + gap) max ∧ (a' = a ∨ (a' < a ∧ a' = b' - gap)))` | `a_pair_always_fits` |
| `kit.field.typed` | `field::typed_number` | A typed number has four characters at most, the minus sign counted. | `d ≤ 9 → typed_number old fresh d = ok n → -999 ≤ n ≤ 9999` | `numbers_are_typed_digit_by_digit` |
| `kit.field.address` | `Control::key` on `Address` | The held part is always one of the five, and a key changes no other part. | `held ≤ 4 → key (Address {parts, held, …}) k shift fresh = ok (_, Address {parts', held', …}) → held' ≤ 4 ∧ ∀ j ≠ held, parts'[j] = parts[j]` | `values_stay_inside_their_limits`, `an_address_is_typed_part_by_part` |

## 9. Rulers and sizes

| ID | Governs | Promise | Statement | Seen to hold by |
|---|---|---|---|---|
| `kit.ruler.clamp` | `ruler::clamp` | The result is inside the limits, and a value that is inside stays as it is. | `low ≤ high → clamp v low high = ok (max low (min v high))` | `rulers_place_and_find_values` |
| `kit.ruler.forward` | `ruler::place` | A larger value never stands before a smaller one. | `(∀ j, stops[j].value < stops[j+1].value ∧ stops[j].percent ≤ stops[j+1].percent) → v ≤ w → place stops v ≤ place stops w` | `a_ruler_never_turns_back` |
| `kit.ruler.nearest` | `ruler::nearest` | Of the values the field can take, the one nearest to the hand is chosen, and the smallest of equally near ones. | `min ≤ max → 1 ≤ step → Small min, max, step → nearest stops q min max step = ok r → (∃ k ≥ 0, r = min + k * step) ∧ r ≤ max ∧ ∀ k ≥ 0, min + k * step ≤ max → far r ≤ far (min + k * step) ∧ (min + k * step < r → far r < far (min + k * step))` where `far v = |place stops v - percent q|` | `a_ruler_never_turns_back` |
| `kit.ruler.even` | `ruler::even` | On an even ruler the result is a whole number of steps from the start and at most half a step beyond the end. | `min ≤ max → 1 ≤ step → Small min, max, step → even q min max step = ok r → min ≤ r ∧ 2 * (r - max) ≤ step ∧ step ∣ (r - min)` | `a_ruler_never_turns_back` |
| `kit.layout.width` | `layout::width` | A panel has one of two widths, and only folding changes it. | `width s shut = ok 453 ∨ width s shut = ok 1040` and `s = Alone ∨ s = Wide → width s true = width s false` | `panels_and_lists_have_their_sizes` |
| `kit.layout.scale` | `layout::scale` | A panel is never drawn larger than it is, and it fits into the room if there is any. | `scale w room = ok (a, b) → 0 < b ∧ a ≤ b ∧ (0 < room → w * a ≤ room * b)` | `what_is_drawn_stays_inside` |
| `kit.layout.scroll_mark` | `layout::scroll_mark` | A scroll mark appears if the content is more than 2 px longer than its window. It is at least 24 px long and keeps 4 px from both ends. | `content < 2^31 → window < 2^31 → scroll_mark window content scroll = ok r → (r = none ↔ window = 0 ∨ content ≤ window + 2) ∧ ∀ m, r = some m → 24 ≤ m.length ∧ 4 ≤ m.top ∧ (32 ≤ window → m.top + m.length ≤ window - 4)` | `what_is_drawn_stays_inside` |
| `kit.layout.in_view` | `layout::kept_in_view` | After the choice of a long list has moved, its whole line can be seen. | `line < 2^31 → scroll < 2^31 → 40 ≤ window < 2^31 → kept_in_view line window scroll = ok r → r ≤ line ∧ line + 36 ≤ r + window` | `what_is_drawn_stays_inside` |
| `kit.fit.ways` | `fit::ways` | There is always a way to write a sentence, and the first is the whole sentence in full size. | `ways ps name = ok ws → ws ≠ [] ∧ ws[0] = { text := sentence ps, size := SIZES[0], tight := false }` | `there_is_always_a_way_to_write_it`, `a_sentence_gets_shorter_step_by_step` |

## 10. Helpers the proofs above will need

These are not for the owner to judge. They say that small parts behave as their names suggest.

| ID | Governs | Statement |
|---|---|---|
| `kit.stack.lifo` | `Todo` | `abs t = reverse (take t.count t.slots)`; `t.count ≤ len t.slots` always; `push t x = ok t' → abs t' = x :: abs t`; `pop t = ok (r, t') → r = head? (abs t) ∧ abs t' = tail (abs t)`; `next t = ok (head? (abs t))` |
| `kit.plain.around` | `plain::around` | `0 < n → i < n → around (some i) n true = ok ((i + 1) % n) ∧ around (some i) n false = ok ((i + n - 1) % n)` |
| `kit.plain.place_in` | `plain::place_in` | `place_in l w = ok r → (r = none ↔ w ∉ l) ∧ ∀ k, r = some k → l[k] = w ∧ ∀ j < k, l[j] ≠ w` |
| `kit.plain.alike` | `plain::alike`, `plain::is` | `alike a b = ok (a == b)`, `is a t = ok (a == some t)`, if the `==` of the inner type is equality |
| `kit.text.same` | `text::same`, `text::copy`, `text::part` | `same a b = ok (a == b)`, `copy a = ok a`, `part a i j = ok (a.extract i j)` |
| `kit.clock.take_out` | `clock::take_out` | `take_out b i = ok (r, b') → r = b[i]? ∧ b' = b.eraseIdx i` |
| `kit.value.eq` | `Value`, `Owner` | their hand-written `==` is equality, and `Value::clone v = ok v` |

## What is deliberately not promised

- **That the marker stays in sight whatever the panel does.** A panel can fold its page or open a field nobody sees (question 10 in `ENGINE.md`).
- **That every lost draft is told to the user.** The original loses some without a word (questions 1, 2, 3, 14, 19, 20). The crate follows it on the screen, so the promise only says that the panel is told. If the owner decides that the user must see a word each time, `kit.draft.not_lost` becomes stronger by leaving out `DraftLost`.
- **That a `Turn` always ends.** One step always does. But a panel may answer every drawing with another request, for ever.
- **What a sentence looks like.** `desk::words` is outside the core.
- **That a refusing panel is obeyed.** `Act::Put` and `Act::Set` may put a value into a field that the field itself calls wrong; then the bar says so.

## What the translator makes of the core

The core was shaped to what Charon and Aeneas accept, as measured on this machine. On 31 December 2026 the whole core went through in one run of about eight minutes: 20,704 lines of Lean, no errors, and Lean 4.38.0-rc2 accepts the file. That shows that the core can be reasoned about. It proves none of the contracts.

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

For the proofs themselves: loops become `loop` in Lean, and each needs a reason why it ends. For the loops that count up to a length this is simple. `Engine::go_on` needs a measure on the list of things to do, and `Engine::until` one on the number of saves on their way, the message and the seconds left.
