-- Generated from the contracts in the Rust source. Do not edit.
-- Every `sorry` stands for a proof that Proof.lean must supply.
import KitCore.Model
import KitCore.Definitions.m_specs_engine_lean
open Aeneas Aeneas.Std Result ControlFlow Error
namespace kit_core

/-- kit.bar.order: Outside questions, countdowns and bars that hold, the bar says the first of these that there is: why something was refused, a wrong value, a failed save, a save on its way, news, what the pointer is on, the marked field, the sentence at rest. -/
theorem contract_kit_bar_order :
    ∀ (e : core.engine.Engine) (l : core.say.Line), ¬ Asking e →
              core.engine.speak.Engine.is_counting_aloud e = ok false → e.view.bar.holds = false →
                core.engine.speak.Engine.line e = ok l →
                  FirstToSpeak (Sentences e) (l.source, l.say, l.tone) ∨
                  ((∀ x ∈ Sentences e, x = ok none) ∧ core.engine.speak.Engine.at_rest e = ok (l.source, l.say, l.tone)) :=
  sorry

/-- kit.bar.refusal_first: Why something was refused is said before everything else. Only a question, which first names a wrong value, and a countdown keep the bar. -/
theorem contract_kit_bar_refusal_first :
    ∀ (e : core.engine.Engine) (l : core.say.Line) (w : core.say.Word), e.word = some w → w.tone = .Why →
              ¬ Asking e → core.engine.speak.Engine.is_counting_aloud e = ok false →
                core.engine.speak.Engine.line e = ok l → l.source = .Refusal ∧ l.say = w.say :=
  sorry

/-- kit.clock.take_out: Taking one save out of the list gives back that save, and the others keep their order. -/
theorem contract_kit_clock_take_out :
    ∀ (busy : alloc.vec.Vec core.memory.OnItsWay) (i : Std.Usize),
          ∃ r busy', core.engine.clock.take_out busy i = ok (r, busy') ∧
            r = busy.val[i.val]? ∧ busy'.val = busy.val.eraseIdx i.val :=
  sorry

/-- kit.command.asleep: A command that sleeps is never run by the user. This takes the names of the commands in one drawing to be different. -/
theorem contract_kit_command_asleep :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (es : List core.input.Effect), Rest e →
          CommandsDiffer e → User i → Turn AnyDrawing NoAct now e i es e' →
            ∀ id on, .Command id on ∈ es → ∃ c ∈ e.view.commands.val, c.id = id ∧
              (∀ d ∈ e.view.commands.val, d.id = id → d.asleep = false) :=
  sorry

/-- kit.command.question: While a question is open, no key runs a command that is not in the question. This takes the names of the commands in one drawing to be different. -/
theorem contract_kit_command_question :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (press : core.input.Press) (es : List core.input.Effect), Rest e →
          CommandsDiffer e → Asking e → Turn AnyDrawing NoAct now e (.Key press) es e' →
            ∀ id on, .Command id on ∈ es → ∃ c ∈ e.view.commands.val, c.id = id ∧
              (∀ d ∈ e.view.commands.val, d.id = id → d.place = .Question) :=
  sorry

/-- kit.command.two_presses: While the page cannot be seen, one press of a letter never runs a command that is only on the page, unless Enter does the same or the panel marked it as direct. This takes the names of the commands in one drawing to be different. -/
theorem contract_kit_command_two_presses :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (press : core.input.Press) (es : List core.input.Effect), Rest e →
          CommandsDiffer e → ¬ Asking e → core.engine.focus.Engine.page_seen e = ok false →
            press.alt = true ∨ press.ctrl = true → (∃ letter, press.key = .Char letter) →
              Turn AnyDrawing NoAct now e (.Key press) es e' →
                ∀ id on, .Command id on ∈ es → ∀ c ∈ e.view.commands.val, c.id = id → OnPage c.place →
                  c.primary = true ∨ c.direct = true :=
  sorry

/-- kit.draft.again: When a field that is open already is opened again, its edit goes on: what was typed stays in the field and counts as typed, and Esc gives the same as before. -/
theorem contract_kit_draft_again :
    ∀ (e e' : core.engine.Engine) (k : Std.Usize) (opened : Bool), e.edit ≠ none → e.field = some k →
          core.engine.edit.Engine.enter e k = ok (opened, e') →
            e'.edit = e.edit ∧ e'.field = some k ∧ ∀ v, Shows e k v → Shows e' k v :=
  sorry

/-- kit.draft.enter: While no question is open, and nothing was typed in an open edit, neither Enter nor Tab nor the panel can save an old text: what they save is what the field holds now. If another value than that is in sight, Enter saves nothing and closes the edit, and the field shows what it holds now. This leaves out the short pause after a question, in which a second Enter does nothing, and what the panel may do before it answers. -/
theorem contract_kit_draft_enter :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (es : List core.input.Effect)
          (d : core.engine.Edit) (k : Std.Usize) (f : core.field.Field), Rest e → ¬ Asking e → e.edit = some d →
            d.typed = false → e.field = some k → e.view.fields.val[k.val]? = some f → SavesEdit i →
              Turn AnyDrawing NoAct now e i es e' →
                (∀ id v, .Save id v ∈ es →
                  id = f.id ∧ Shows e k v ∧ HoldsNow e k v ∧ f.mixed = false ∧ d.mixed = none) ∧
                (∀ press, i = .Key press → press.key = .Enter → e.calm_until.val ≤ now.val → ¬ Shows e k d.before →
                  e'.edit = none ∧ e'.field = some k ∧ (∀ id v, .Save id v ∉ es) ∧
                    (CanShow e k (Began d) → Shows e' k (Began d))) :=
  sorry

/-- kit.draft.esc: Outside the log, Esc in an open edit brings back what the field holds, closes the edit, stays where it is, and saves nothing. -/
theorem contract_kit_draft_esc :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (press : core.input.Press) (es : List core.input.Effect)
          (d : core.engine.Edit) (k : Std.Usize), Rest e → ¬ Asking e → e.edit = some d → e.field = some k →
            press.key = .Escape → press.alt = false → press.ctrl = false → e.panel.log ≠ some e.state →
              Turn AnyDrawing NoAct now e (.Key press) es e' →
                e'.edit = none ∧ e'.state = e.state ∧ e'.focus = e.focus ∧ e'.field = e.field ∧ (∀ id v, .Save id v ∉ es) ∧
                  ∀ f, e.view.fields.val[k.val]? = some f → Holds f.control (Began d) →
                    ∃ g, e'.view.fields.val[k.val]? = some g ∧ core.field.Control.value g.control = ok (Began d) :=
  sorry

/-- kit.draft.news: When the field of an open edit comes to hold another value, in a new drawing of the panel or in one laid over it, the text stays as it is and Esc gives the new value. This leaves out the case where the new value is exactly the text that was typed. -/
theorem contract_kit_draft_news :
    (∀ (e e' : core.engine.Engine) (c : core.memory.Carried) (k : Std.Usize) (v : core.field.Value),
          core.view.View.any_field e.view c.field = ok (some k) → HoldsNow e k v →
            core.engine.edit.Engine.resume e c false = ok (true, e') →
              (c.mixed = false → CanShow e k c.draft → Shows e' k c.draft) ∧
              ∃ d, e'.edit = some d ∧ e'.field = some k ∧ (¬ (c.typed = true ∧ v = c.draft) → Began d = v)) ∧
        (∀ (e e' : core.engine.Engine) (view : core.view.View) (bar : Bool) (d : core.engine.Edit) (k : Std.Usize)
          (f n : core.field.Field) (v : core.field.Value), FieldsDiffer e → (view.fields.val.map (fun f => f.id)).Nodup →
            e.edit = some d → e.field = some k → e.view.fields.val[k.val]? = some f → f.zone ≠ .Question →
              n ∈ view.fields.val → n.zone ≠ .Question → n.id = f.id → Brings e n v →
                core.engine.act.Engine.follow e view bar = ok e' →
                  (∀ text, Shows e k text → Shows e' k text) ∧
                  ∃ d', e'.edit = some d' ∧ e'.field = some k ∧ (¬ (d.typed = true ∧ Shows e k v) → Began d' = v)) :=
  sorry

/-- kit.draft.not_lost: A changed draft is never lost in silence. After any input but one that throws it away on purpose, it is still open or waits behind something, in both cases with the value it had, or it is shown as refused, or the panel was told of a newer value of the field, or its field was saved, or the bar says or will say that nothing was changed, or the panel was told that it is lost. -/
theorem contract_kit_draft_not_lost :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (es : List core.input.Effect)
          (id : core.ids.FieldId) (label : core.ids.Label) (v : core.field.Value), Rest e → ¬ OnPurpose e i →
            Draft e id label v → Turn AnyDrawing NoAct now e i es e' → Accounted id label v es e' :=
  sorry

/-- kit.draft.owner: A value kept for one thing is never found under another thing or another field. -/
theorem contract_kit_draft_owner :
    ∀ (m m' : core.memory.Memory) (o : core.memory.Owner) (f : core.ids.FieldId)
              (v : core.field.Value), core.memory.Memory.keep m o f v = ok m' →
              core.memory.Memory.value m' o f = ok (some v) ∧
              ∀ o' f', (o', f') ≠ (o, f) →
                core.memory.Memory.value m' o' f' = core.memory.Memory.value m o' f' :=
  sorry

/-- kit.draft.refused: When the panel was told to save an open edit of a field that does something, and the next thing it does is to open the field again, the edit goes on as it was: the value stays in the field and counts as typed if it did, and Esc gives the same as before. The field has the marker. As when any field is opened, the next digit begins a new number, and what was said of an older value, that it was refused or not saved, is over. -/
theorem contract_kit_draft_refused :
    ∀ (e e1 e2 : core.engine.Engine) (d : core.engine.Edit) (k : Std.Usize) (f : core.field.Field)
          (v : core.field.Value), e.edit = some d → e.field = some k → e.view.fields.val[k.val]? = some f →
            f.acts = true → (∀ on, f.control ≠ .Switch on) → .Save f.id v ∉ e.out.val →
              core.engine.edit.Engine.save e = ok e1 → .Save f.id v ∈ e1.out.val →
                core.engine.edit.Engine.enter e1 k = ok (true, e2) →
                  e2.edit = some d ∧ e2.focus = .Field ∧ e2.field = some k ∧ Shows e2 k v ∧
                    e2.view.fields.val[k.val]? = some (JustOpened f) :=
  sorry

/-- kit.draft.tab: While no question is open, Tab and Shift Tab do with an open edit what Enter does. What the field shows is saved if it may be saved now, and nothing else is. A wrong value is not saved, and a changed one is not while the service is busy. Then the marker stays at the field and the value in sight: a wrong one with its edit closed, as the panel is told, and the other with its edit still open. So a field that leads to another state does not lead there. Only in a field that does something, and that does not say that Tab keeps its value, they save nothing: the panel is told that the edit was dropped, and the field shows again what it holds, if it can, as after Esc. Of a field that stands for several values this says only that nothing is saved. It leaves out an old text that nobody typed, the short pause after a question, in which a second Enter does nothing, and what the panel may do before it answers. -/
theorem contract_kit_draft_tab :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (es : List core.input.Effect)
          (d : core.engine.Edit) (k : Std.Usize) (f : core.field.Field) (v : core.field.Value), Rest e → ¬ Asking e →
            e.edit = some d → e.field = some k → e.view.fields.val[k.val]? = some f →
              core.field.Control.value f.control = ok v → SavesEdit i → Turn AnyDrawing NoAct now e i es e' →
                (TabDrops f i → .Discarded f.id ∈ es ∧ (∀ id w, .Save id w ∉ es) ∧
                  (CanShow e k (Began d) → Shows e' k (Began d))) ∧
                (¬ TabDrops f i → (∀ press, i = .Key press → press.key = .Enter → e.calm_until.val ≤ now.val) →
                  d.typed = true ∨ v = d.before ∧ (f.mixed = true ↔ d.mixed ≠ none) →
                    (MaySave f d v → .Save f.id v ∈ es) ∧
                    (∀ id w, .Save id w ∈ es → id = f.id ∧ w = v ∧ MaySave f d v) ∧
                    (f.wait ≠ none → v ≠ d.before → core.field.Field.is_invalid f = ok false →
                      e'.edit = some d ∧ e'.focus = .Field ∧ e'.field = some k ∧ Shows e' k v ∧ e'.state = e.state) ∧
                    (f.mixed = false → core.field.Field.is_invalid f = ok true → .Invalid f.id ∈ es ∧
                      e'.edit = none ∧ e'.focus = .Field ∧ e'.field = some k ∧ Shows e' k v ∧ e'.state = e.state)) :=
  sorry

/-- kit.draft.untouched: An edit that waited behind something, and in which nothing was typed, comes back showing what its field holds now, and Esc gives the same. So Enter cannot save an old value that nobody typed. -/
theorem contract_kit_draft_untouched :
    ∀ (e e' : core.engine.Engine) (c : core.memory.Carried) (k : Std.Usize) (v : core.field.Value),
          c.typed = false → core.view.View.any_field e.view c.field = ok (some k) → HoldsNow e k v →
            core.engine.edit.Engine.resume e c true = ok (true, e') →
              (Shows e k v ∨ c.mixed = false ∧ CanShow e k v → Shows e' k v) ∧
              ∃ d, e'.edit = some d ∧ e'.field = some k ∧ Began d = v :=
  sorry

/-- kit.draft.valid: What the user does never saves a value the field itself knows to be wrong. This takes the names of the fields in one drawing to be different. -/
theorem contract_kit_draft_valid :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (es : List core.input.Effect), Rest e →
          FieldsDiffer e → User i → Turn AnyDrawing NoAct now e i es e' →
            ∀ id v, .Save id v ∈ es → ∃ f ∈ e.view.fields.val, f.id = id ∧
              ∀ g ∈ e.view.fields.val, g.id = id →
                ∃ c, core.field.Control.put g.control v = ok c ∧ core.field.Field.is_invalid (WithControl g c) = ok false :=
  sorry

/-- kit.draft.waited: A draft that waited behind something comes back as it was typed, and Esc then gives what its field holds now. This leaves out the case where the field holds exactly the text that was typed. -/
theorem contract_kit_draft_waited :
    ∀ (e e' : core.engine.Engine) (c : core.memory.Carried) (k : Std.Usize) (v : core.field.Value),
          c.typed = true → core.view.View.any_field e.view c.field = ok (some k) → HoldsNow e k v →
            core.engine.edit.Engine.resume e c true = ok (true, e') →
              (c.mixed = false → CanShow e k c.draft → Shows e' k c.draft) ∧
              ∃ d, e'.edit = some d ∧ e'.field = some k ∧ (v ≠ c.draft → Began d = v) :=
  sorry

/-- kit.field.address: The held part is always one of the five, and a key changes no other part. -/
theorem contract_kit_field_address :
    ∀ (parts : Array (Option Std.U32) 5#usize)
              (held : Std.Usize) (moved_on : Bool) (k : core.field.FieldKey) (shift fresh : Bool),
              held.val ≤ 4 → ∃ took parts' held' moved_on' fresh',
                core.field.Control.key (.Address parts held moved_on) k shift fresh
                  = ok (took, .Address parts' held' moved_on', fresh') ∧
                held'.val ≤ 4 ∧ ∀ j : Nat, j ≠ held.val → parts'.val[j]? = parts.val[j]? :=
  sorry

/-- kit.field.choice: A choice holds nothing, or one of its options. -/
theorem contract_kit_field_choice :
    ∀ (options : alloc.vec.Vec core.field.Choice)
              (chosen : Option core.ids.OptionId) (layout : core.field.Layout) (v : core.field.Value)
              (k : core.field.FieldKey) (shift fresh : Bool),
              (chosen = none ∨ ∃ x ∈ options.val, chosen = some x.id) →
              (∃ chosen', core.field.Control.put (.Pick options chosen layout) v
                  = ok (.Pick options chosen' layout) ∧
                (chosen' = none ∨ ∃ x ∈ options.val, chosen' = some x.id)) ∧
              (∃ took chosen' fresh', core.field.Control.key (.Pick options chosen layout) k shift fresh
                  = ok (took, .Pick options chosen' layout, fresh') ∧
                (chosen' = none ∨ ∃ x ∈ options.val, chosen' = some x.id)) :=
  sorry

/-- kit.field.pair: The two marks keep their distance and their limits. The mark in the hand goes where it is asked to, as far as that allows, and the other moves only if it is pushed. -/
theorem contract_kit_field_pair :
    ∀ (a b «to» min max gap : Std.I64) (m : core.field.End),
          0 ≤ gap.val → min.val ≤ a.val → a.val + gap.val ≤ b.val → b.val ≤ max.val →
          -2^62 < min.val → max.val < 2^62 →
          ∃ a' b', core.field.moved_pair (a, b) m «to» (min, max) gap = ok (a', b') ∧
            min.val ≤ a'.val ∧ a'.val + gap.val ≤ b'.val ∧ b'.val ≤ max.val ∧
            (m = core.field.End.Lower →
              a'.val = Max.max min.val (Min.min («to»).val (max.val - gap.val)) ∧
              (b' = b ∨ (b.val < b'.val ∧ b'.val = a'.val + gap.val))) ∧
            (m = core.field.End.Upper →
              b'.val = Max.max (min.val + gap.val) (Min.min («to»).val max.val) ∧
              (a' = a ∨ (a'.val < a.val ∧ a'.val = b'.val - gap.val))) :=
  sorry

/-- kit.field.slider: A slider never leaves its limits. -/
theorem contract_kit_field_slider :
    ∀ (value min max step big : Std.I64)
              (stops : alloc.vec.Vec core.ruler.Stop) (v : core.field.Value) (k : core.field.FieldKey)
              (shift fresh : Bool), min.val ≤ value.val → value.val ≤ max.val →
              (∃ value', core.field.Control.put (.Slider value min max step big stops) v
                  = ok (.Slider value' min max step big stops) ∧
                min.val ≤ value'.val ∧ value'.val ≤ max.val) ∧
              (∃ took value' fresh', core.field.Control.key (.Slider value min max step big stops) k shift fresh
                  = ok (took, .Slider value' min max step big stops, fresh') ∧
                min.val ≤ value'.val ∧ value'.val ≤ max.val) :=
  sorry

/-- kit.field.typed: A typed number has four characters at most, the minus sign counted. -/
theorem contract_kit_field_typed :
    ∀ (old : Option Std.I64) (fresh : Bool) (digit : Std.U32),
          digit.val ≤ 9 → ∃ n, core.field.typed_number old fresh digit = ok n ∧
            -999 ≤ n.val ∧ n.val ≤ 9999 :=
  sorry

/-- kit.find.rank: The order is by rank, equal ones in the panel's order, and no row is lost or doubled. -/
theorem contract_kit_find_rank :
    ∀ (rows : Slice core.find.Row)
          (words : Slice (alloc.vec.Vec Std.U32)),
          core.find.rank rows words = fail maximumSizeExceeded ∨
          ∃ rows' whole, core.find.rank rows words = ok rows' ∧
            core.find.whole_search words = ok whole ∧ rows'.val.Perm rows.val ∧
            rows'.val.Pairwise (fun a b => ∃ x y : Std.U32,
              core.find.rank_in a (alloc.vec.Vec.deref whole) words = ok x ∧
              core.find.rank_in b (alloc.vec.Vec.deref whole) words = ok y ∧
              (x.val < y.val ∨ (x.val = y.val ∧ a.place.val ≤ b.place.val))) :=
  sorry

/-- kit.find.shown: A row is shown if it is the one to keep, or if it is of the kind asked for, is not hidden by a setting, and every word is somewhere in its text or at the beginning of one of its extra words. -/
theorem contract_kit_find_shown :
    ∀ (r : core.find.Row) (a : core.find.Ask),
          ∃ b, core.find.is_shown r a = ok b ∧
            (b = true ↔ a.keep = some r.id ∨
              ((∀ k, a.only = some k → k ∈ r.kinds.val) ∧ r.allowed = true ∧
                ∀ w ∈ a.words.val, w.val <:+: r.text.val ∨ ∃ x ∈ r.words.val, w.val <+: x.val)) :=
  sorry

/-- kit.find.sift: Looking for something only hides and shows rows, and the number is right. -/
theorem contract_kit_find_sift :
    ∀ (rows : Slice core.find.Row) (a : core.find.Ask),
          ∃ n rows', core.find.sift rows a = ok (n, rows') ∧
            rows'.val.length = rows.val.length ∧
            (∀ (k : Nat) (r : core.find.Row), rows.val[k]? = some r → ∃ b, core.find.is_shown r a = ok b ∧
              rows'.val[k]? = some (core.find.Row.mk r.id r.«name» r.text r.words r.kinds r.away r.helper
                r.allowed r.leads_to r.enter r.heading r.place (!b))) ∧
            n.val = rows'.val.countP (fun r => !r.hidden) :=
  sorry

/-- kit.fit.ways: There is always a way to write a sentence, and the first is the whole sentence in full size. -/
theorem contract_kit_fit_ways :
    ∀ (parts : Slice core.fit.Part) (longest : alloc.vec.Vec Std.U32),
          core.fit.ways parts longest = fail maximumSizeExceeded ∨
          ∃ ways whole, core.fit.ways parts longest = ok ways ∧
            core.fit.sentence parts (Slice.len parts) = ok whole ∧
            ways.val[0]? = some (core.fit.Way.mk whole (core.fit.Size.mk 130#u32 100#u32) false) :=
  sorry

/-- kit.focus.edit: Only a marked field is edited, and never a switch. -/
theorem contract_kit_focus_edit :
    ∀ (e : core.engine.Engine), Rest e → e.edit ≠ none →
          e.focus = .Field ∧ ∃ k f, e.field = some k ∧ e.view.fields.val[k.val]? = some f ∧ ∀ on, f.control ≠ .Switch on :=
  sorry

/-- kit.focus.escape: Escape in the list leads one step outwards: it folds an open page away, and if there is none to fold the shell gets it and closes the panel. Nothing else changes: the waiting drafts, the search and the bar's message stay as they are, and only what every key ends is over, such as the bar's words about what the pointer is on. This is for a list that no question, settings or log lies over, and where no command is marked for Escape. -/
theorem contract_kit_focus_escape :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (press : core.input.Press) (o : core.engine.Outcome), Rest e →
          e.focus = .List → ¬ Covered e → (∀ c ∈ e.view.commands.val, c.on_esc = false) →
            press.key = .Escape → press.alt = false → press.ctrl = false →
              core.engine.Engine.handle e now (.Key press) = ok (o, e') →
                o.effects.val = [] ∧ o.awaits = .Nothing ∧ e'.state = e.state ∧ e'.view = e.view ∧ e'.focus = .List ∧
                  e'.selected = e.selected ∧ OnlyAKey e e' ∧
                  (FoldsAway e → o.handled = .Used ∧ e'.shut = true ∧ e'.memory = WithShut e.memory true) ∧
                  (¬ FoldsAway e → o.handled = .ToShell ∧ e'.shut = e.shut ∧ e'.memory = e.memory) :=
  sorry

/-- kit.focus.exists: A marked field exists, and so does the selected row. -/
theorem contract_kit_focus_exists :
    ∀ (e : core.engine.Engine), Rest e →
          (∀ k, e.field = some k → k.val < e.view.fields.val.length) ∧
          (∀ r, e.selected = some r → ∃ x ∈ e.view.rows.val, x.id = r) :=
  sorry

/-- kit.focus.in_sight: What the user does never takes the marker out of sight, if no question was open. This is for a panel that does nothing of its own before it has answered, and for a last drawing that asks for no field to be opened at once. A marker that is on the fields where there is none counts as in sight. -/
theorem contract_kit_focus_in_sight :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (es : List core.input.Effect), Rest e →
          User i → InSight e → ¬ Asking e → Turn AnyDrawing NoAct now e i es e' → e'.view.start_on = none → InSight e' :=
  sorry

/-- kit.focus.one: The marker is in one place. When it is in the search or in the list, no field is marked and none is edited. -/
theorem contract_kit_focus_one :
    ∀ (e : core.engine.Engine), Rest e → e.focus ≠ .Field → e.field = none ∧ e.edit = none :=
  sorry

/-- kit.focus.search: The marker is in the search only while there is one that can be used, and never while a question is open. -/
theorem contract_kit_focus_search :
    ∀ (e : core.engine.Engine), Rest e → e.focus = .Search →
          core.engine.focus.Engine.search_open e = ok true ∧ ¬ Asking e :=
  sorry

/-- kit.focus.stop: Tab leads to a field that can be seen and used and is not being saved, or it stays where it is. It leads nowhere only if there is no such field. -/
theorem contract_kit_focus_stop :
    ∀ (e : core.engine.Engine) (forward : Bool), Reach e →
              ∃ r, core.engine.focus.Engine.step e forward = ok r ∧
                (∀ k, r = some k → core.engine.focus.Engine.is_stop e k = ok true ∧
                  ∃ f, e.view.fields.val[k.val]? = some f ∧ (f.saving = false ∨ e.field = some k)) ∧
                (r = none → ∀ k f, core.engine.focus.Engine.is_stop e k = ok true → e.view.fields.val[k.val]? = some f →
                  f.saving = true) :=
  sorry

/-- kit.layout.in_view: After the choice of a long list has moved, its whole line can be seen. -/
theorem contract_kit_layout_in_view :
    ∀ (line window scroll : Std.U32),
          line.val < 2147483648 → scroll.val < 2147483648 → 40 ≤ window.val → window.val < 2147483648 →
          ∃ r, core.layout.kept_in_view line window scroll = ok r ∧
            r.val ≤ line.val ∧ line.val + 36 ≤ r.val + window.val :=
  sorry

/-- kit.layout.scale: A panel is never drawn larger than it is, and it fits into the room if there is any. -/
theorem contract_kit_layout_scale :
    ∀ (w room : Std.U32),
          ∃ a b, core.layout.scale w room = ok (a, b) ∧ 0 < b.val ∧ a.val ≤ b.val ∧
            (0 < room.val → w.val * a.val ≤ room.val * b.val) :=
  sorry

/-- kit.layout.scroll_mark: A scroll mark appears if the content is more than 2 px longer than its window. It is at least 24 px long and keeps 4 px from both ends. -/
theorem contract_kit_layout_scroll_mark :
    ∀ (window content scroll : Std.U32),
          content.val < 2147483648 → window.val < 2147483648 →
          ∃ r, core.layout.scroll_mark window content scroll = ok r ∧
            (r = none ↔ window.val = 0 ∨ content.val ≤ window.val + 2) ∧
            ∀ m, r = some m → 24 ≤ m.length.val ∧ 4 ≤ m.top.val ∧
              (32 ≤ window.val → m.top.val + m.length.val + 4 ≤ window.val) :=
  sorry

/-- kit.layout.width: A panel has one of two widths, and only folding changes it. -/
theorem contract_kit_layout_width :
    ∀ (s : core.view.Shape) (shut : Bool),
          ∃ r, core.layout.width s shut = ok r ∧ (r.val = 453 ∨ r.val = 1040) ∧
            (s = core.view.Shape.Alone ∨ s = core.view.Shape.Wide →
              ∀ other, core.layout.width s other = ok r) :=
  sorry

/-- kit.plain.alike: Two optional things are alike if both are there and equal, or if neither is there. -/
theorem contract_kit_plain_alike :
    ∀ (T : Type) (d : DecidableEq T) (e : core.cmp.PartialEq T T) (c : core.marker.Copy T),
          (∀ x y, e.eq x y = ok (decide (x = y))) →
          (∀ a b, core.plain.alike e c a b = ok (decide (a = b))) ∧
          (∀ a t, core.plain.is e c a t = ok (decide (a = some t))) :=
  sorry

/-- kit.plain.around: In a ring, one step forward from the last place leads to the first, and one step back from the first to the last. -/
theorem contract_kit_plain_around :
    ∀ (i n : Std.Usize), i.val < n.val →
          (∃ r, core.plain.around (some i) n true = ok r ∧ r.val = (i.val + 1) % n.val) ∧
          (∃ r, core.plain.around (some i) n false = ok r ∧ r.val = (i.val + n.val - 1) % n.val) :=
  sorry

/-- kit.plain.place_in: The first place of a number in a list is found, and nothing if it is not in it. -/
theorem contract_kit_plain_place_in :
    ∀ (l : Slice Std.Usize) (w : Std.Usize),
          ∃ r, core.plain.place_in l w = ok r ∧ (r = none ↔ w ∉ l.val) ∧
            ∀ k, r = some k → l.val[k.val]? = some w ∧ ∀ j, j < k.val → l.val[j]? ≠ some w :=
  sorry

/-- kit.ruler.clamp: The result is inside the limits, and a value that is inside stays as it is. -/
theorem contract_kit_ruler_clamp :
    ∀ (v low high : Std.I64), low.val ≤ high.val →
          ∃ r, core.ruler.clamp v low high = ok r ∧ r.val = max low.val (min v.val high.val) ∧
            low.val ≤ r.val ∧ r.val ≤ high.val ∧
            (low.val ≤ v.val → v.val ≤ high.val → r = v) :=
  sorry

/-- kit.ruler.even: On an even ruler the result is a whole number of steps from the start and at most half a step beyond the end. -/
theorem contract_kit_ruler_even :
    ∀ (q : core.ruler.Point) (min max step : Std.I64),
          min.val ≤ max.val → 1 ≤ step.val →
          -2^61 < min.val → max.val < 2^61 → step.val < 2^61 →
          ∃ r, core.ruler.even q min max step = ok r ∧ min.val ≤ r.val ∧
            2 * (r.val - max.val) ≤ step.val ∧ step.val ∣ (r.val - min.val) :=
  sorry

/-- kit.ruler.forward: A larger value never stands before a smaller one. -/
theorem contract_kit_ruler_forward :
    ∀ (stops : Slice core.ruler.Stop) (v w : Std.I64),
          (∀ (j : Nat) (a b : core.ruler.Stop), stops.val[j]? = some a → stops.val[j+1]? = some b →
            a.value.val < b.value.val ∧ a.percent.val ≤ b.percent.val) →
          v.val ≤ w.val → ∃ p q, core.ruler.place stops v = ok p ∧ core.ruler.place stops w = ok q ∧
            p.val ≤ q.val :=
  sorry

/-- kit.ruler.nearest: Of the values the field can take, the one nearest to the hand is chosen, and the smallest of equally near ones. -/
theorem contract_kit_ruler_nearest :
    ∀ (stops : Slice core.ruler.Stop) (q : core.ruler.Point)
          (min max step : Std.I64), min.val ≤ max.val → 1 ≤ step.val →
          ∃ r p a, core.ruler.nearest stops q min max step = ok r ∧
            core.ruler.Point.percent q = ok p ∧ core.ruler.place stops r = ok a ∧
            (∃ k : Nat, r.val = min.val + k * step.val) ∧ r.val ≤ max.val ∧
            ∀ (v : Std.I64) (k : Nat), v.val = min.val + k * step.val → v.val ≤ max.val →
              ∃ b, core.ruler.place stops v = ok b ∧ |a.val - p.val| ≤ |b.val - p.val| ∧
                (v.val < r.val → |a.val - p.val| < |b.val - p.val|) :=
  sorry

/-- kit.save.ends: Nothing that is due is left behind: when time has gone on, every save still on its way ends later. -/
theorem contract_kit_save_ends :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (es : List core.input.Effect), Rest e → e.now.val ≤ now.val →
          now.val < U64.max → Turn AnyDrawing AnyAct now e .Tick es e' → ∀ b ∈ e'.memory.busy.val, now.val < b.until.val :=
  sorry

/-- kit.save.one_by_one: If the service of the panel takes one save after another, no two overlap. -/
theorem contract_kit_save_one_by_one :
    ∀ (e : core.engine.Engine), Rest e → e.panel.single = true →
          ∀ (i j : Nat) (a b : core.memory.OnItsWay), i ≠ j →
            e.memory.busy.val[i]? = some a → e.memory.busy.val[j]? = some b →
              a.until.val ≤ b.queued_until.val ∨ b.until.val ≤ a.queued_until.val :=
  sorry

/-- kit.save.waits: A field is drawn as waiting only while it is also drawn as being saved, unless the panel drew it otherwise. -/
theorem contract_kit_save_waits :
    ∀ (p : core.view.Panel) (e : core.engine.Engine), ReachBy DrawnQuiet p e →
          ∀ f ∈ e.view.fields.val, f.waits = true → f.saving = true :=
  sorry

/-- kit.stack.lifo: The list of things to do is a stack: what was put on it last comes off first, and nothing else changes. -/
theorem contract_kit_stack_lifo :
    (∃ t, core.engine.stack.Todo.new = ok t ∧ t.count.val ≤ t.slots.val.length ∧
                t.slots.val.take t.count.val = []) ∧
              ∀ t : core.engine.stack.Todo, t.count.val ≤ t.slots.val.length →
                (∀ x t', core.engine.stack.Todo.push t x = ok t' →
                  t'.count.val ≤ t'.slots.val.length ∧
                  t'.slots.val.take t'.count.val = t.slots.val.take t.count.val ++ [x]) ∧
                (∃ r t', core.engine.stack.Todo.pop t = ok (r, t') ∧
                  t'.count.val ≤ t'.slots.val.length ∧
                  r = (t.slots.val.take t.count.val).getLast? ∧
                  t'.slots.val.take t'.count.val = (t.slots.val.take t.count.val).dropLast) ∧
                core.engine.stack.Todo.next t = ok (t.slots.val.take t.count.val).getLast? :=
  sorry

/-- kit.step.awaits: What a step reports and what the engine says when asked are the same. -/
theorem contract_kit_step_awaits :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (o : core.engine.Outcome), Reach e →
              core.engine.Engine.handle e now i = ok (o, e') → core.engine.Engine.awaits e' = ok o.awaits :=
  sorry

/-- kit.step.not_now: An input the engine cannot take now is refused, and nothing changes, not even the clock. -/
theorem contract_kit_step_not_now :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (o : core.engine.Outcome), Reach e →
              core.engine.Engine.handle e now i = ok (o, e') → o.handled = .NotNow →
                o.effects.val = [] ∧ e' = e :=
  sorry

/-- kit.step.one_question: At most one effect of a step needs something from the caller. It is the last one, and the engine then waits for exactly that. -/
theorem contract_kit_step_one_question :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (o : core.engine.Outcome), Reach e →
              core.engine.Engine.handle e now i = ok (o, e') →
                (∀ (k : Nat) (x : core.input.Effect), k + 1 < o.effects.val.length → o.effects.val[k]? = some x → ¬ AsksCaller x) ∧
                (∀ s, o.effects.val.getLast? = some (.Show s) → o.awaits = .Drawing s) ∧
                (∀ x, o.effects.val.getLast? = some x → core.input.Effect.needs_answer x = ok true → o.awaits = .Answer) :=
  sorry

/-- kit.step.total: Whatever arrives, at whatever time, the engine neither panics nor runs for ever. The one thing that can stop it is a list too long for the memory of any machine. -/
theorem contract_kit_step_total :
    ∀ (e : core.engine.Engine) (now : Std.U64) (i : core.input.Input), Reach e →
              (∃ o e', core.engine.Engine.handle e now i = ok (o, e')) ∨
                core.engine.Engine.handle e now i = fail .maximumSizeExceeded :=
  sorry

/-- kit.step.when: It refuses exactly these: anything but a drawing while it waits for one, and anything but an answer or an act of the panel while it waits for an answer. -/
theorem contract_kit_step_when :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (o : core.engine.Outcome), Reach e →
              core.engine.Engine.handle e now i = ok (o, e') →
                (o.handled = .NotNow ↔
                  ((∃ s, core.engine.Engine.awaits e = ok (.Drawing s)) ∧ ¬ ∃ view, i = .Drawn view) ∨
                  (core.engine.Engine.awaits e = ok .Answer ∧ i ≠ .Answered ∧ ¬ ∃ a, i = .Act a)) :=
  sorry

/-- kit.text.same: Two texts are the same if all their letters are, a copy has the letters of the original, and a part has those between its two ends. -/
theorem contract_kit_text_same :
    (∀ (a b : Slice Std.U32), core.text.same a b = ok (decide (a = b))) ∧
          (∀ (a : Slice Std.U32), ∃ v, core.text.copy a = ok v ∧ v.val = a.val) ∧
          (∀ (a : Slice Std.U32) (i j : Std.Usize),
            ∃ v, core.text.part a i j = ok v ∧ v.val = a.val.extract i.val j.val) :=
  sorry

/-- kit.time.cut: It makes no difference whether time passes in one piece or in two. -/
theorem contract_kit_time_cut :
    ∀ (draw : core.ids.StateId → core.view.View) (e e1 e2 e3 : core.engine.Engine) (a b : Std.U64)
          (es1 es2 es3 : List core.input.Effect), Rest e → e.now.val ≤ a.val → a.val ≤ b.val →
            Turn (fun s view => view = draw s) NoAct a e .Tick es1 e1 →
            Turn (fun s view => view = draw s) NoAct b e1 .Tick es2 e2 →
            Turn (fun s view => view = draw s) NoAct b e .Tick es3 e3 → es3 = es1 ++ es2 ∧ e3 = e2 :=
  sorry

/-- kit.value.eq: Two values, or two owners, are equal if everything in them is, and the copy of a value is that value. -/
theorem contract_kit_value_eq :
    (∀ a b : core.field.Value, ∃ r,
                core.field.Value.Insts.CoreCmpPartialEqValue.eq a b = ok r ∧ (r = true ↔ a = b)) ∧
              (∀ a b : core.memory.Owner, ∃ r,
                core.memory.Owner.Insts.CoreCmpPartialEqOwner.eq a b = ok r ∧ (r = true ↔ a = b)) ∧
              (∀ a : core.field.Value, core.field.Value.Insts.CoreCloneClone.clone a = ok a) :=
  sorry

end kit_core
