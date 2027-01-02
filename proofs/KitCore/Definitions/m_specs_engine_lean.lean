-- Generated from a hand-written file in the project repository. Do not edit.
module
public import Aeneas
public import KitCore.Model
@[expose] public section
open Aeneas Aeneas.Std Result ControlFlow Error
noncomputable section
namespace kit_core

/-! What the contracts of the engine talk about: the steps it takes, the states it can get into,
and a few plain facts about its drawing. -/

/-- `e` comes from a new engine for the panel `p` by any number of steps, at any times, with inputs
that all satisfy `ok`. Nothing is assumed about the panel or the caller beyond that. -/
inductive ReachBy (ok : core.input.Input → Prop) (p : core.view.Panel) : core.engine.Engine → Prop
  | new (e : core.engine.Engine) : core.engine.Engine.new p = .ok e → ReachBy ok p e
  | step (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (o : core.engine.Outcome) :
      ReachBy ok p e → ok i → core.engine.Engine.handle e now i = .ok (o, e') → ReachBy ok p e'

/-- The engine can get into this state. -/
def Reach (e : core.engine.Engine) : Prop := ∃ p, ReachBy (fun _ => True) p e

/-- The engine can get into this state, and it waits for nothing. -/
def Rest (e : core.engine.Engine) : Prop := Reach e ∧ core.engine.Engine.awaits e = ok .Nothing

/-- This input comes from the person at the panel, not from the panel or the clock. -/
def User : core.input.Input → Prop
  | .Act _ | .Drawn _ | .Answered | .Tick => False
  | _ => True

/-- The caller has to do something about this effect: draw a state, or answer. -/
def AsksCaller : core.input.Effect → Prop
  | .Show _ => True
  | x => core.input.Effect.needs_answer x = ok true

/-- One input at the time `now`, with everything that follows from it until the engine waits for
nothing: a wanted drawing is handed in, which `draws` must allow for the wanted state, a wanted answer
is given, and before that answer the panel may do what `acts` allows. The effects are all those told on
the way, in their order. -/
inductive Turn (draws : core.ids.StateId → core.view.View → Prop) (acts : core.input.Act → Prop) (now : Std.U64) :
    core.engine.Engine → core.input.Input → List core.input.Effect → core.engine.Engine → Prop
  | last (e e' : core.engine.Engine) (i : core.input.Input) (o : core.engine.Outcome) :
      core.engine.Engine.handle e now i = .ok (o, e') → o.awaits = .Nothing → Turn draws acts now e i o.effects.val e'
  | drawn (e e1 e' : core.engine.Engine) (i : core.input.Input) (o : core.engine.Outcome) (s : core.ids.StateId)
      (view : core.view.View) (es : List core.input.Effect) :
      draws s view → core.engine.Engine.handle e now i = .ok (o, e1) → o.awaits = .Drawing s →
      Turn draws acts now e1 (.Drawn view) es e' → Turn draws acts now e i (o.effects.val ++ es) e'
  | answered (e e1 e' : core.engine.Engine) (i : core.input.Input) (o : core.engine.Outcome)
      (es : List core.input.Effect) :
      core.engine.Engine.handle e now i = .ok (o, e1) → o.awaits = .Answer →
      Turn draws acts now e1 .Answered es e' → Turn draws acts now e i (o.effects.val ++ es) e'
  | acted (e e1 e' : core.engine.Engine) (i : core.input.Input) (o : core.engine.Outcome) (a : core.input.Act)
      (es : List core.input.Effect) :
      acts a → core.engine.Engine.handle e now i = .ok (o, e1) → o.awaits = .Answer →
      Turn draws acts now e1 (.Act a) es e' → Turn draws acts now e i (o.effects.val ++ es) e'

/-- The panel may draw a state in any way it likes. -/
def AnyDrawing : core.ids.StateId → core.view.View → Prop := fun _ _ => True

/-- The panel may do anything before it answers. -/
def AnyAct : core.input.Act → Prop := fun _ => True

/-- The panel does nothing before it answers. -/
def NoAct : core.input.Act → Prop := fun _ => False

/-- A question is open. -/
def Asking (e : core.engine.Engine) : Prop := e.view.question ≠ none

/-- The names of the commands in the drawing are all different. -/
def CommandsDiffer (e : core.engine.Engine) : Prop := (e.view.commands.val.map (fun c => c.id)).Nodup

/-- The names of the fields in the drawing are all different. -/
def FieldsDiffer (e : core.engine.Engine) : Prop := (e.view.fields.val.map (fun f => f.id)).Nodup

/-- A command that is only on the page. -/
def OnPage : core.view.Place → Prop
  | .Page | .Tab _ => True
  | _ => False

/-- The drawing the panel hands in shows no field as being saved or as waiting. -/
def DrawnQuiet : core.input.Input → Prop
  | .Drawn view => ∀ f ∈ view.fields.val, f.saving = false ∧ f.waits = false
  | _ => True

/-- A sentence for the bar: where it comes from, what it says and in what tone. -/
abbrev Sentence := core.say.Source × core.say.Say × core.say.Tone

/-- What the bar could say outside a question, the most important first: why something was refused, a
wrong value, a failed save, a save on its way, news, what the pointer is on, the marked field. -/
def Sentences (e : core.engine.Engine) : List (Result (Option Sentence)) :=
  [core.engine.speak.Engine.refusal e, core.engine.speak.Engine.says_invalid e,
   core.engine.speak.Engine.says_failed e, core.engine.speak.Engine.says_saving e,
   core.engine.speak.Engine.news e, core.engine.speak.Engine.says_pointed e,
   core.engine.speak.Engine.says_field e]

/-- `s` is the first sentence of the list, and all before it have nothing to say. -/
def FirstToSpeak (list : List (Result (Option Sentence))) (s : Sentence) : Prop :=
  ∃ before after, list = before ++ ok (some s) :: after ∧ ∀ x ∈ before, x = ok none

/-- The field's control can hold this value: when it is put in, it is there. -/
def Holds (c : core.field.Control) (v : core.field.Value) : Prop :=
  ∃ c', core.field.Control.put c v = ok c' ∧ core.field.Control.value c' = ok v

/-- The value Escape gives back: the one shown for several values, or the last good one. When the field
comes to hold another value under the edit, it is that one. -/
def Began (edit : core.engine.Edit) : core.field.Value := edit.mixed.getD edit.before

/-- The field at `k` holds the value `v` now: what Escape gives back if it is open, or else the last good
one. If it stands for several values, `v` is the one it shows. -/
def HoldsNow (e : core.engine.Engine) (k : Std.Usize) (v : core.field.Value) : Prop :=
  ∃ f, e.view.fields.val[k.val]? = some f ∧ (f.mixed = true → core.field.Control.value f.control = ok v) ∧
    ((∃ d, e.edit = some d ∧ e.field = some k ∧ d.before = v) ∨
      ((e.edit = none ∨ e.field ≠ some k) ∧ core.field.Field.last_good f = ok v))

/-- The field at `k` shows the value `v`. -/
def Shows (e : core.engine.Engine) (k : Std.Usize) (v : core.field.Value) : Prop :=
  ∃ f, e.view.fields.val[k.val]? = some f ∧ core.field.Control.value f.control = ok v

/-- The field at `k` can show the value `v`. -/
def CanShow (e : core.engine.Engine) (k : Std.Usize) (v : core.field.Value) : Prop :=
  ∃ f, e.view.fields.val[k.val]? = some f ∧ Holds f.control v

/-- The panel is laid over an open panel, and for the field that `n` draws this says that it holds `v` now:
what was saved for it, or else what is drawn. -/
def Brings (e : core.engine.Engine) (n : core.field.Field) (v : core.field.Value) : Prop :=
  ∃ owner settings saved, core.engine.focus.Engine.owner e = ok owner ∧
    core.engine.focus.Engine.in_settings e = ok settings ∧
    core.engine.draw.Engine.kept e owner n.id settings = ok saved ∧
    (saved = some v ∨ (saved = none ∧ core.field.Control.value n.control = ok v))

/-- This saves the open edit: Enter, Tab, Shift Tab, or the panel by itself. -/
def SavesEdit : core.input.Input → Prop
  | .Key press => press.alt = false ∧ (press.key = .Enter ∧ press.shift = false ∨ press.key = .Tab ∧ press.ctrl = false)
  | .Act .Save => True
  | _ => False

/-- Tab was pressed in the field `f`, which does something and does not say that Tab keeps its value. -/
def TabDrops (f : core.field.Field) : core.input.Input → Prop
  | .Key press => press.key = .Tab ∧ f.acts = true ∧ f.tab_keeps = false
  | _ => False

/-- The value `v` that the field `f` shows in the open edit `d` may be saved now: it does not stand for
several ones, the field does not call it wrong, and its service is not busy, or `v` is what the field had. -/
def MaySave (f : core.field.Field) (d : core.engine.Edit) (v : core.field.Value) : Prop :=
  f.mixed = false ∧ core.field.Field.is_invalid f = ok false ∧ (f.wait = none ∨ v = d.before)

/-- The field as it is when it was just opened and nothing is said of an older value: the next digit begins
a new number, and it has neither a refused value nor a failed save. -/
def JustOpened (f : core.field.Field) : core.field.Field := { f with fresh := true, good := none, failed := none }

/-- The marker can be seen: the search is open, no question lies over the list, the marked field shows. -/
def InSight (e : core.engine.Engine) : Prop :=
  match e.focus with
  | .Search => core.engine.focus.Engine.search_open e = ok true
  | .List => ¬ Asking e
  | .Field => ∀ k, e.field = some k → core.engine.focus.Engine.field_seen e k = ok true

/-- A question, the panel's settings or its log lies over the list. -/
def Covered (e : core.engine.Engine) : Prop :=
  Asking e ∨ core.engine.focus.Engine.in_settings e = ok true ∨ e.panel.log = some e.state

/-- There is a list with an open page beside it that can be folded away. -/
def FoldsAway (e : core.engine.Engine) : Prop :=
  core.engine.focus.Engine.first_row e ≠ ok none ∧ e.view.has_page = true ∧ e.shut = false ∧
    (e.view.shape = .Open ∨ e.view.shape = .Narrow)

/-- From `e` to `e'` nothing changed but what every key changes: the clock, what the pointer is on, a held
Alt, the pause for a second Enter, and what the engine keeps only while it works. The two parts that change
when a page is folded, `shut` and `memory`, are left out here: who uses this says what became of them. -/
def OnlyAKey (e e' : core.engine.Engine) : Prop :=
  e' = { e with
    now := e'.now, pointed := e'.pointed, alt_since := e'.alt_since, calm_until := e'.calm_until,
    just_left := e'.just_left, search_before := e'.search_before, todo := e'.todo, after := e'.after, out := e'.out,
    shut := e'.shut, memory := e'.memory }

/-- The same memory, but it says whether the page is folded away. -/
def WithShut (m : core.memory.Memory) (shut : Bool) : core.memory.Memory := { m with shut := some shut }

/-- `c` is an open edit that is kept behind something: a question, the settings or the log. -/
def SetAside (e : core.engine.Engine) (c : core.memory.Carried) : Prop :=
  e.in_hand = some c ∨ (∃ b, e.behind = some b ∧ b.open = some c) ∨ e.memory.settings.open = some c ∨
    ∃ b, e.memory.log = some b ∧ b.open = some c

/-- `e` holds a draft of the field `id`, called `label`, with the value `v`: it is being edited and was
changed, or it is kept behind something, or it was refused and is still shown. -/
inductive Draft (e : core.engine.Engine) : core.ids.FieldId → core.ids.Label → core.field.Value → Prop
  | edited (d : core.engine.Edit) (k : Std.Usize) (f : core.field.Field) (v : core.field.Value) :
      ¬ Asking e → e.edit = some d → e.field = some k → e.view.fields.val[k.val]? = some f → f.mixed = false →
      core.field.Control.value f.control = ok v → v ≠ d.before → Draft e f.id f.name v
  | carried (c : core.memory.Carried) :
      SetAside e c → c.draft ≠ c.before → c.mixed = false → Draft e c.field c.name c.draft
  | refused (k : Std.Usize) (f : core.field.Field) (v : core.field.Value) :
      e.view.fields.val[k.val]? = some f → e.field ≠ some k → f.good ≠ none → f.zone ≠ .Question →
      core.field.Control.value f.control = ok v → Draft e f.id f.name v

/-- This throws a draft away on purpose, or the panel changes values by itself: Esc, a slider let go
far away, and what the panel does to values. -/
def OnPurpose (e : core.engine.Engine) : core.input.Input → Prop
  | .Key press => press.key = .Escape
  | .DragEnd => ∃ g, e.gesture = some g ∧ g.away = true
  | .Act (.Put _ _) | .Act (.Set _ _) | .Act (.Remember _ _ _) | .Act (.Invalid _ _) | .Act (.Failed _ _)
  | .Act .Forget | .Act (.Context _) | .Act (.EditPart _ _) | .Act .Reset => True
  | _ => False

/-- The sentence says that the field called `label` was left unchanged. -/
def TellsOf (label : core.ids.Label) : core.say.Say → Prop
  | .Unchanged l => l = label
  | .Saved (some l) _ => l = label
  | .Became (some l) _ _ => l = label
  | _ => False

/-- The bar says, or will say, that the field `id` called `label` was left unchanged. -/
def BarTells (e : core.engine.Engine) (id : core.ids.FieldId) (label : core.ids.Label) : Prop :=
  (∃ w, e.word = some w ∧ (TellsOf label w.say ∨ ∃ l, w.left = some l ∧ l.field = id)) ∨
  (∃ say tone, e.later = some (say, tone) ∧ TellsOf label say)

/-- The draft `v` of the field `id` called `label` is not lost in silence: it is still open or kept,
and has that value, or it is shown as refused, or the step told the panel of it, or the bar tells of it. -/
def Accounted (id : core.ids.FieldId) (label : core.ids.Label) (v : core.field.Value)
    (es : List core.input.Effect) (e : core.engine.Engine) : Prop :=
  (e.edit ≠ none ∧ ∃ k f, e.field = some k ∧ e.view.fields.val[k.val]? = some f ∧ f.id = id ∧
    core.field.Control.value f.control = ok v) ∨
  (∃ c, SetAside e c ∧ c.field = id ∧ c.draft = v) ∨
  (∃ f ∈ e.view.fields.val, f.id = id ∧ f.good ≠ none ∧ core.field.Control.value f.control = ok v) ∨
  (∃ w, .Save id w ∈ es) ∨ .Invalid id ∈ es ∨ .DraftLost id ∈ es ∨ (∃ w, w ≠ v ∧ .Changed id w ∈ es) ∨
  BarTells e id label

/-- The same field with another control. -/
def WithControl (f : core.field.Field) (c : core.field.Control) : core.field.Field := { f with control := c }

end kit_core
