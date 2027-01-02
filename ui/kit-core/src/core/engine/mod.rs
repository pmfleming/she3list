//! The engine itself.
//!
//! One call takes one input and gives back what the panel has to do. Twice
//! the engine has to stop in the middle of something and ask: for a drawing
//! of a state, and for the panel's part of a save or a command, because the
//! panel may then decide to go elsewhere. What remains to be done meanwhile
//! is kept as plain data, on the list `todo`; the last entry comes first.

mod act;
mod clock;
mod command;
mod draw;
mod edit;
mod focus;
mod hand;
mod keys;
mod search;
mod settings;
mod speak;
mod stack;

use super::field::{FieldKey, Value};
use super::ids::{CommandId, FieldId, Label, RowId, StateId, TabId};
use super::input::{Awaits, Effect, Handled, Input};
use super::memory::{Behind, BehindLog, Carried, Memory, Owner, WasAt};
use super::say::{Left, Say, Tone, Word};
use super::text::{Selection, Text};
use super::view::{Bar, Goto, Homes, Look, Panel, Service, Shape, View};
use stack::Todo;
use tv_contract::{contract, module_contract};

/// How long a message stands, in milliseconds.
pub const WORD_MS: u64 = 2600;
/// How long a save takes, in milliseconds.
pub const SAVE_MS: u64 = 450;
/// How long Enter rests after it answered a question, in milliseconds.
pub const CALM_MS: u64 = 400;
/// How long a click is ignored after a gesture, in milliseconds.
pub const SPENT_MS: u64 = 80;
/// How long Alt must be down before the keys light up, in milliseconds.
pub const ALT_MS: u64 = 250;
/// How far a slider is pulled away before it lets go, in pixels.
pub const AWAY_PX: u32 = 60;

/// Which of the three places has the marker.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Focus {
    /// The search box.
    Search,
    /// The selected row.
    List,
    /// A field, if there is one.
    Field,
}

/// An open edit. The draft itself is in the field.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct Edit {
    /// What Esc gives back: what the field holds now.
    pub before: Value,
    /// The field stands for several different values; this one is shown for them.
    pub mixed: Option<Value>,
    /// A key, the hand or the panel has changed the value since the edit was
    /// opened, even if it is the old one again. Also if it was opened on a value
    /// that had been refused.
    pub typed: bool,
}

/// An edit that the panel was told to save. If it opens the field again before it has
/// answered, the edit goes on as it was.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
struct Sent {
    /// Where its field is.
    place: usize,
    edit: Edit,
}

/// A gesture of the hand on one field.
#[derive(Clone, Copy)]
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq))]
pub struct Gesture {
    /// The field.
    pub field: usize,
    /// Its edit or its page is over. It does nothing any more.
    pub dead: bool,
    /// The hand is too far away from the line.
    pub away: bool,
    /// The panel does not want it saved.
    pub stay: bool,
    /// The panel reads the hand by itself.
    pub own: bool,
    /// The mark of a pair that was taken.
    pub end: Option<super::field::End>,
}

/// A countdown that runs.
#[derive(Clone, Copy)]
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq))]
pub struct Counting {
    /// Seconds left.
    pub left: u32,
    /// When the next second is over.
    pub next: u64,
    /// It has come to its end.
    pub ended: bool,
}

/// What remains to be done, once the engine has got its answer.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
enum Then {
    /// An empty place in the list.
    Nothing,
    /// Waits for a drawing.
    Drawing(StateId),
    /// Waits for the panel.
    Answer,
    /// The search keeps the marker and its chosen part.
    KeepSearch(Selection),
    /// The marker goes into the search: nothing was found.
    IntoSearch,
    /// The panel has seen that a row was chosen.
    RowTold {
        row: RowId,
        leads_to: Option<StateId>,
        to: Focus,
        left: Option<Left>,
    },
    /// A row was chosen that has a drawing of its own.
    RowDrawn {
        row: RowId,
        to: Focus,
        left: Option<Left>,
    },
    /// The search goes on after the settings were closed for it.
    SearchHome { lost: Option<Left> },
    /// The search goes on after "nothing found" was closed.
    SearchAgain { had: bool },
    /// The settings are closed.
    SettingsLeft { said: Option<Left> },
    /// The settings are open; show this tab.
    SettingsTab(TabId),
    /// The log of a stand-alone panel is closed.
    LogLeft(Option<BehindLog>),
    /// The panel has seen a save.
    Saved {
        field: FieldId,
        place: usize,
        state: StateId,
        drawing: u32,
    },
    /// Go there.
    Go(Goto),
    /// The panel has seen a save in a field that leads to another state.
    LeadsOn {
        state: StateId,
        place: usize,
        drawing: u32,
    },
    /// Tab goes on to the next field.
    NextField {
        from: usize,
        drawing: u32,
        forward: bool,
    },
    /// The panel has seen that a countdown ended.
    TimeIsUp,
    /// The panel has seen a command that leads somewhere.
    CommandLeads {
        state: StateId,
        goto: Goto,
        done: Option<Label>,
        left: Option<Left>,
    },
    /// A command has led somewhere.
    CommandLed {
        done: Option<Label>,
        left: Option<Left>,
    },
    /// The panel has seen F5.
    Looked {
        state: StateId,
        drawing: u32,
        words: u32,
        service: bool,
        bad: bool,
    },
    /// The pointer's sentence goes.
    PointerOff,
    /// Time goes on to here.
    Until(u64),
    /// Say this if nothing else is said.
    SayLater(Say, Tone),
    /// Say this.
    SayNow(Say, Tone),
    /// Say that this was left unchanged.
    SayLeft(Left),
    /// Choose the first visible row if the chosen one is hidden.
    Reselect(Focus),
}

module_contract! {
    id = "kit.focus.one",
    promise = "The marker is in one place. When it is in the search or in the list, no field is marked and none is edited.",
    statement = r#"
        ∀ (e : core.engine.Engine), Rest e → e.focus ≠ .Field → e.field = none ∧ e.edit = none
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.focus.exists",
    promise = "A marked field exists, and so does the selected row.",
    statement = r#"
        ∀ (e : core.engine.Engine), Rest e →
          (∀ k, e.field = some k → k.val < e.view.fields.val.length) ∧
          (∀ r, e.selected = some r → ∃ x ∈ e.view.rows.val, x.id = r)
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.focus.edit",
    promise = "Only a marked field is edited, and never a switch.",
    statement = r#"
        ∀ (e : core.engine.Engine), Rest e → e.edit ≠ none →
          e.focus = .Field ∧ ∃ k f, e.field = some k ∧ e.view.fields.val[k.val]? = some f ∧ ∀ on, f.control ≠ .Switch on
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.focus.search",
    promise = "The marker is in the search only while there is one that can be used, and never while a question is open.",
    statement = r#"
        ∀ (e : core.engine.Engine), Rest e → e.focus = .Search →
          core.engine.focus.Engine.search_open e = ok true ∧ ¬ Asking e
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.focus.in_sight",
    promise = "What the user does never takes the marker out of sight, if no question was open. This is for a panel that does nothing of its own before it has answered, and for a last drawing that asks for no field to be opened at once. A marker that is on the fields where there is none counts as in sight.",
    statement = r#"
        ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (es : List core.input.Effect), Rest e →
          User i → InSight e → ¬ Asking e → Turn AnyDrawing NoAct now e i es e' → e'.view.start_on = none → InSight e'
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.focus.escape",
    promise = "Escape in the list leads one step outwards: it folds an open page away, and if there is none to fold the shell gets it and closes the panel. Nothing else changes: the waiting drafts, the search and the bar's message stay as they are, and only what every key ends is over, such as the bar's words about what the pointer is on. This is for a list that no question, settings or log lies over, and where no command is marked for Escape.",
    statement = r#"
        ∀ (e e' : core.engine.Engine) (now : Std.U64) (press : core.input.Press) (o : core.engine.Outcome), Rest e →
          e.focus = .List → ¬ Covered e → (∀ c ∈ e.view.commands.val, c.on_esc = false) →
            press.key = .Escape → press.alt = false → press.ctrl = false →
              core.engine.Engine.handle e now (.Key press) = ok (o, e') →
                o.effects.val = [] ∧ o.awaits = .Nothing ∧ e'.state = e.state ∧ e'.view = e.view ∧ e'.focus = .List ∧
                  e'.selected = e.selected ∧ OnlyAKey e e' ∧
                  (FoldsAway e → o.handled = .Used ∧ e'.shut = true ∧ e'.memory = WithShut e.memory true) ∧
                  (¬ FoldsAway e → o.handled = .ToShell ∧ e'.shut = e.shut ∧ e'.memory = e.memory)
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.draft.not_lost",
    promise = "A changed draft is never lost in silence. After any input but one that throws it away on purpose, it is still open or waits behind something, in both cases with the value it had, or it is shown as refused, or the panel was told of a newer value of the field, or its field was saved, or the bar says or will say that nothing was changed, or the panel was told that it is lost.",
    statement = r#"
        ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (es : List core.input.Effect)
          (id : core.ids.FieldId) (label : core.ids.Label) (v : core.field.Value), Rest e → ¬ OnPurpose e i →
            Draft e id label v → Turn AnyDrawing NoAct now e i es e' → Accounted id label v es e'
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.draft.esc",
    promise = "Outside the log, Esc in an open edit brings back what the field holds, closes the edit, stays where it is, and saves nothing.",
    statement = r#"
        ∀ (e e' : core.engine.Engine) (now : Std.U64) (press : core.input.Press) (es : List core.input.Effect)
          (d : core.engine.Edit) (k : Std.Usize), Rest e → ¬ Asking e → e.edit = some d → e.field = some k →
            press.key = .Escape → press.alt = false → press.ctrl = false → e.panel.log ≠ some e.state →
              Turn AnyDrawing NoAct now e (.Key press) es e' →
                e'.edit = none ∧ e'.state = e.state ∧ e'.focus = e.focus ∧ e'.field = e.field ∧ (∀ id v, .Save id v ∉ es) ∧
                  ∀ f, e.view.fields.val[k.val]? = some f → Holds f.control (Began d) →
                    ∃ g, e'.view.fields.val[k.val]? = some g ∧ core.field.Control.value g.control = ok (Began d)
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.draft.waited",
    promise = "A draft that waited behind something comes back as it was typed, and Esc then gives what its field holds now. This leaves out the case where the field holds exactly the text that was typed.",
    statement = r#"
        ∀ (e e' : core.engine.Engine) (c : core.memory.Carried) (k : Std.Usize) (v : core.field.Value),
          c.typed = true → core.view.View.any_field e.view c.field = ok (some k) → HoldsNow e k v →
            core.engine.edit.Engine.resume e c true = ok (true, e') →
              (c.mixed = false → CanShow e k c.draft → Shows e' k c.draft) ∧
              ∃ d, e'.edit = some d ∧ e'.field = some k ∧ (v ≠ c.draft → Began d = v)
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.draft.untouched",
    promise = "An edit that waited behind something, and in which nothing was typed, comes back showing what its field holds now, and Esc gives the same. So Enter cannot save an old value that nobody typed.",
    statement = r#"
        ∀ (e e' : core.engine.Engine) (c : core.memory.Carried) (k : Std.Usize) (v : core.field.Value),
          c.typed = false → core.view.View.any_field e.view c.field = ok (some k) → HoldsNow e k v →
            core.engine.edit.Engine.resume e c true = ok (true, e') →
              (Shows e k v ∨ c.mixed = false ∧ CanShow e k v → Shows e' k v) ∧
              ∃ d, e'.edit = some d ∧ e'.field = some k ∧ Began d = v
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.draft.news",
    promise = "When the field of an open edit comes to hold another value, in a new drawing of the panel or in one laid over it, the text stays as it is and Esc gives the new value. This leaves out the case where the new value is exactly the text that was typed.",
    statement = r#"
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
                  ∃ d', e'.edit = some d' ∧ e'.field = some k ∧ (¬ (d.typed = true ∧ Shows e k v) → Began d' = v))
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.draft.enter",
    promise = "While no question is open, and nothing was typed in an open edit, neither Enter nor Tab nor the panel can save an old text: what they save is what the field holds now. If another value than that is in sight, Enter saves nothing and closes the edit, and the field shows what it holds now. This leaves out the short pause after a question, in which a second Enter does nothing, and what the panel may do before it answers.",
    statement = r#"
        ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (es : List core.input.Effect)
          (d : core.engine.Edit) (k : Std.Usize) (f : core.field.Field), Rest e → ¬ Asking e → e.edit = some d →
            d.typed = false → e.field = some k → e.view.fields.val[k.val]? = some f → SavesEdit i →
              Turn AnyDrawing NoAct now e i es e' →
                (∀ id v, .Save id v ∈ es →
                  id = f.id ∧ Shows e k v ∧ HoldsNow e k v ∧ f.mixed = false ∧ d.mixed = none) ∧
                (∀ press, i = .Key press → press.key = .Enter → e.calm_until.val ≤ now.val → ¬ Shows e k d.before →
                  e'.edit = none ∧ e'.field = some k ∧ (∀ id v, .Save id v ∉ es) ∧
                    (CanShow e k (Began d) → Shows e' k (Began d)))
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.draft.tab",
    promise = "While no question is open, Tab and Shift Tab do with an open edit what Enter does. What the field shows is saved if it may be saved now, and nothing else is. A wrong value is not saved, and a changed one is not while the service is busy. Then the marker stays at the field and the value in sight: a wrong one with its edit closed, as the panel is told, and the other with its edit still open. So a field that leads to another state does not lead there. Only in a field that does something, and that does not say that Tab keeps its value, they save nothing: the panel is told that the edit was dropped, and the field shows again what it holds, if it can, as after Esc. Of a field that stands for several values this says only that nothing is saved. It leaves out an old text that nobody typed, the short pause after a question, in which a second Enter does nothing, and what the panel may do before it answers.",
    statement = r#"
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
                      e'.edit = none ∧ e'.focus = .Field ∧ e'.field = some k ∧ Shows e' k v ∧ e'.state = e.state))
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.draft.again",
    promise = "When a field that is open already is opened again, its edit goes on: what was typed stays in the field and counts as typed, and Esc gives the same as before.",
    statement = r#"
        ∀ (e e' : core.engine.Engine) (k : Std.Usize) (opened : Bool), e.edit ≠ none → e.field = some k →
          core.engine.edit.Engine.enter e k = ok (opened, e') →
            e'.edit = e.edit ∧ e'.field = some k ∧ ∀ v, Shows e k v → Shows e' k v
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.draft.refused",
    promise = "When the panel was told to save an open edit of a field that does something, and the next thing it does is to open the field again, the edit goes on as it was: the value stays in the field and counts as typed if it did, and Esc gives the same as before. The field has the marker. As when any field is opened, the next digit begins a new number, and what was said of an older value, that it was refused or not saved, is over.",
    statement = r#"
        ∀ (e e1 e2 : core.engine.Engine) (d : core.engine.Edit) (k : Std.Usize) (f : core.field.Field)
          (v : core.field.Value), e.edit = some d → e.field = some k → e.view.fields.val[k.val]? = some f →
            f.acts = true → (∀ on, f.control ≠ .Switch on) → .Save f.id v ∉ e.out.val →
              core.engine.edit.Engine.save e = ok e1 → .Save f.id v ∈ e1.out.val →
                core.engine.edit.Engine.enter e1 k = ok (true, e2) →
                  e2.edit = some d ∧ e2.focus = .Field ∧ e2.field = some k ∧ Shows e2 k v ∧
                    e2.view.fields.val[k.val]? = some (JustOpened f)
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.draft.valid",
    promise = "What the user does never saves a value the field itself knows to be wrong. This takes the names of the fields in one drawing to be different.",
    statement = r#"
        ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (es : List core.input.Effect), Rest e →
          FieldsDiffer e → User i → Turn AnyDrawing NoAct now e i es e' →
            ∀ id v, .Save id v ∈ es → ∃ f ∈ e.view.fields.val, f.id = id ∧
              ∀ g ∈ e.view.fields.val, g.id = id →
                ∃ c, core.field.Control.put g.control v = ok c ∧ core.field.Field.is_invalid (WithControl g c) = ok false
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.save.ends",
    promise = "Nothing that is due is left behind: when time has gone on, every save still on its way ends later.",
    statement = r#"
        ∀ (e e' : core.engine.Engine) (now : Std.U64) (es : List core.input.Effect), Rest e → e.now.val ≤ now.val →
          now.val < U64.max → Turn AnyDrawing AnyAct now e .Tick es e' → ∀ b ∈ e'.memory.busy.val, now.val < b.until.val
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.save.one_by_one",
    promise = "If the service of the panel takes one save after another, no two overlap.",
    statement = r#"
        ∀ (e : core.engine.Engine), Rest e → e.panel.single = true →
          ∀ (i j : Nat) (a b : core.memory.OnItsWay), i ≠ j →
            e.memory.busy.val[i]? = some a → e.memory.busy.val[j]? = some b →
              a.until.val ≤ b.queued_until.val ∨ b.until.val ≤ a.queued_until.val
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.save.waits",
    promise = "A field is drawn as waiting only while it is also drawn as being saved, unless the panel drew it otherwise.",
    statement = r#"
        ∀ (p : core.view.Panel) (e : core.engine.Engine), ReachBy DrawnQuiet p e →
          ∀ f ∈ e.view.fields.val, f.waits = true → f.saving = true
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.time.cut",
    promise = "It makes no difference whether time passes in one piece or in two.",
    statement = r#"
        ∀ (draw : core.ids.StateId → core.view.View) (e e1 e2 e3 : core.engine.Engine) (a b : Std.U64)
          (es1 es2 es3 : List core.input.Effect), Rest e → e.now.val ≤ a.val → a.val ≤ b.val →
            Turn (fun s view => view = draw s) NoAct a e .Tick es1 e1 →
            Turn (fun s view => view = draw s) NoAct b e1 .Tick es2 e2 →
            Turn (fun s view => view = draw s) NoAct b e .Tick es3 e3 → es3 = es1 ++ es2 ∧ e3 = e2
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.command.asleep",
    promise = "A command that sleeps is never run by the user. This takes the names of the commands in one drawing to be different.",
    statement = r#"
        ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (es : List core.input.Effect), Rest e →
          CommandsDiffer e → User i → Turn AnyDrawing NoAct now e i es e' →
            ∀ id on, .Command id on ∈ es → ∃ c ∈ e.view.commands.val, c.id = id ∧
              (∀ d ∈ e.view.commands.val, d.id = id → d.asleep = false)
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.command.question",
    promise = "While a question is open, no key runs a command that is not in the question. This takes the names of the commands in one drawing to be different.",
    statement = r#"
        ∀ (e e' : core.engine.Engine) (now : Std.U64) (press : core.input.Press) (es : List core.input.Effect), Rest e →
          CommandsDiffer e → Asking e → Turn AnyDrawing NoAct now e (.Key press) es e' →
            ∀ id on, .Command id on ∈ es → ∃ c ∈ e.view.commands.val, c.id = id ∧
              (∀ d ∈ e.view.commands.val, d.id = id → d.place = .Question)
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

module_contract! {
    id = "kit.command.two_presses",
    promise = "While the page cannot be seen, one press of a letter never runs a command that is only on the page, unless Enter does the same or the panel marked it as direct. This takes the names of the commands in one drawing to be different.",
    statement = r#"
        ∀ (e e' : core.engine.Engine) (now : Std.U64) (press : core.input.Press) (es : List core.input.Effect), Rest e →
          CommandsDiffer e → ¬ Asking e → core.engine.focus.Engine.page_seen e = ok false →
            press.alt = true ∨ press.ctrl = true → (∃ letter, press.key = .Char letter) →
              Turn AnyDrawing NoAct now e (.Key press) es e' →
                ∀ id on, .Command id on ∈ es → ∀ c ∈ e.view.commands.val, c.id = id → OnPage c.place →
                  c.primary = true ∨ c.direct = true
    "#,
    definitions = "specs/engine.lean",
    tier = T4,
}

/// The keyboard and field engine of one panel.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct Engine {
    panel: Panel,
    state: StateId,
    view: View,
    /// Counts the drawings.
    drawing: u32,
    shut: bool,
    selected: Option<RowId>,
    focus: Focus,
    /// The field that has the marker, by its place in `view.fields`.
    field: Option<usize>,
    edit: Option<Edit>,
    /// The edit that the panel was just told to save, until it has answered.
    sent: Option<Sent>,
    search_text: Text,
    search_chosen: Selection,
    /// The search and its chosen part before a drawing.
    search_before: Option<(Text, Selection)>,
    memory: Memory,
    back: Option<StateId>,
    word: Option<Word>,
    /// What the present input has left unchanged, if the bar was told so.
    just_left: Option<Left>,
    /// Counts the messages.
    words: u32,
    pointed: Option<(Say, Tone)>,
    /// The sentence of a service message stands as the drawing's own.
    lent: bool,
    /// The service message that lies over this drawing's bar.
    laid: Option<Service>,
    /// News that waits for the end of a question.
    later: Option<(Say, Tone)>,
    behind: Option<Behind>,
    /// An open edit that a command has just taken along.
    in_hand: Option<Carried>,
    gesture: Option<Gesture>,
    spent_until: u64,
    calm_until: u64,
    alt_since: Option<u64>,
    counting: Option<Counting>,
    now: u64,
    todo: Todo,
    after: Todo,
    out: Vec<Effect>,
}

/// What one input has led to.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct Outcome {
    /// What the panel has to do, in this order.
    pub effects: Vec<Effect>,
    /// What became of a key.
    pub handled: Handled,
    /// What the engine waits for.
    pub awaits: Awaits,
}

/// A view with nothing in it, until the first drawing.
fn blank() -> View {
    View {
        shape: Shape::Alone,
        has_page: false,
        search: None,
        rows: Vec::new(),
        selected: None,
        no_selection: true,
        fields: Vec::new(),
        commands: Vec::new(),
        tabs: Vec::new(),
        open_tab: None,
        question: None,
        countdown: None,
        bar: Bar {
            says: Label(0),
            at_rest: false,
            tone: Tone::Plain,
            holds: false,
            runs: false,
            told: false,
            look: Look {
                asleep: true,
                why: None,
                goto: None,
            },
            own_keys: false,
        },
        context: None,
        homes: Homes {
            after_settings: None,
            after_nothing: None,
        },
        start_on: None,
    }
}

impl Engine {
    /// An engine for a panel. It waits for a drawing of the panel's first
    /// state. A panel without states never gets beyond that.
    pub fn new(panel: Panel) -> Engine {
        let home = panel.home().unwrap_or(StateId(0));
        let mut todo = Todo::new();
        todo.push(Then::Drawing(home));
        Engine {
            panel,
            state: home,
            view: blank(),
            drawing: 0,
            shut: false,
            selected: None,
            focus: Focus::List,
            field: None,
            edit: None,
            sent: None,
            search_text: Vec::new(),
            search_chosen: Selection::at(0),
            search_before: None,
            memory: Memory::new(),
            back: None,
            word: None,
            just_left: None,
            words: 0,
            pointed: None,
            lent: false,
            laid: None,
            later: None,
            behind: None,
            in_hand: None,
            gesture: None,
            spent_until: 0,
            calm_until: 0,
            alt_since: None,
            counting: None,
            now: 0,
            todo,
            after: Todo::new(),
            out: Vec::new(),
        }
    }

    /// One input at one moment. `now` is any clock in milliseconds that does
    /// not run backwards; if it does, the later time counts.
    #[contract(
        id = "kit.step.total",
        promise = "Whatever arrives, at whatever time, the engine neither panics nor runs for ever. The one thing that can stop it is a list too long for the memory of any machine.",
        statement = r#"
            ∀ (e : core.engine.Engine) (now : Std.U64) (i : core.input.Input), Reach e →
              (∃ o e', core.engine.Engine.handle e now i = ok (o, e')) ∨
                core.engine.Engine.handle e now i = fail .maximumSizeExceeded
        "#,
        definitions = "specs/engine.lean",
        tier = T4,
    )]
    #[contract(
        id = "kit.step.not_now",
        promise = "An input the engine cannot take now is refused, and nothing changes, not even the clock.",
        statement = r#"
            ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (o : core.engine.Outcome), Reach e →
              core.engine.Engine.handle e now i = ok (o, e') → o.handled = .NotNow →
                o.effects.val = [] ∧ e' = e
        "#,
        definitions = "specs/engine.lean",
        tier = T4,
    )]
    #[contract(
        id = "kit.step.when",
        promise = "It refuses exactly these: anything but a drawing while it waits for one, and anything but an answer or an act of the panel while it waits for an answer.",
        statement = r#"
            ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (o : core.engine.Outcome), Reach e →
              core.engine.Engine.handle e now i = ok (o, e') →
                (o.handled = .NotNow ↔
                  ((∃ s, core.engine.Engine.awaits e = ok (.Drawing s)) ∧ ¬ ∃ view, i = .Drawn view) ∨
                  (core.engine.Engine.awaits e = ok .Answer ∧ i ≠ .Answered ∧ ¬ ∃ a, i = .Act a))
        "#,
        definitions = "specs/engine.lean",
        tier = T4,
    )]
    #[contract(
        id = "kit.step.one_question",
        promise = "At most one effect of a step needs something from the caller. It is the last one, and the engine then waits for exactly that.",
        statement = r#"
            ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (o : core.engine.Outcome), Reach e →
              core.engine.Engine.handle e now i = ok (o, e') →
                (∀ (k : Nat) (x : core.input.Effect), k + 1 < o.effects.val.length → o.effects.val[k]? = some x → ¬ AsksCaller x) ∧
                (∀ s, o.effects.val.getLast? = some (.Show s) → o.awaits = .Drawing s) ∧
                (∀ x, o.effects.val.getLast? = some x → core.input.Effect.needs_answer x = ok true → o.awaits = .Answer)
        "#,
        definitions = "specs/engine.lean",
        tier = T4,
    )]
    pub fn handle(&mut self, now: u64, input: Input) -> Outcome {
        let before = self.now;
        // While the engine waits, its clock stands still: what it does then
        // belongs to the moment of the input it is still busy with.
        if matches!(self.awaits(), Awaits::Nothing) {
            self.just_left = None;
            if now > self.now {
                self.now = now;
            }
        }
        let handled = match (self.awaits(), input) {
            (Awaits::Drawing(state), Input::Drawn(view)) => {
                self.todo.pop();
                self.drawn(state, *view);
                self.go_on();
                Handled::Used
            }
            (Awaits::Drawing(_), _) => Handled::NotNow,
            (Awaits::Answer, Input::Answered) => {
                self.todo.pop();
                self.go_on();
                Handled::Used
            }
            (_, Input::Act(act)) => {
                self.act(act);
                self.go_on();
                Handled::Used
            }
            (Awaits::Answer, _) => Handled::NotNow,
            (Awaits::Nothing, Input::Tick) => {
                self.now = before;
                self.todo.push(Then::Until(now));
                self.go_on();
                Handled::Used
            }
            (Awaits::Nothing, input) => {
                let handled = self.user(input);
                self.go_on();
                handled
            }
        };
        let mut effects = Vec::new();
        core::mem::swap(&mut effects, &mut self.out);
        Outcome {
            effects,
            handled,
            awaits: self.awaits(),
        }
    }

    /// What the engine waits for.
    #[contract(
        id = "kit.step.awaits",
        promise = "What a step reports and what the engine says when asked are the same.",
        statement = r#"
            ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (o : core.engine.Outcome), Reach e →
              core.engine.Engine.handle e now i = ok (o, e') → core.engine.Engine.awaits e' = ok o.awaits
        "#,
        definitions = "specs/engine.lean",
        tier = T4,
    )]
    pub fn awaits(&self) -> Awaits {
        match self.todo.next() {
            Some(Then::Drawing(state)) => Awaits::Drawing(*state),
            Some(Then::Answer) => Awaits::Answer,
            _ => Awaits::Nothing,
        }
    }

    /// Something the user did.
    fn user(&mut self, input: Input) -> Handled {
        match input {
            Input::Key(press) => {
                self.search_before = None;
                return self.key(press);
            }
            Input::Search {
                text,
                folded,
                chosen,
            } => self.search_typed(text, folded, chosen),
            Input::Typed { text, chosen } => self.typed(text, chosen),
            Input::Chosen(chosen) => self.caret_moved(chosen),
            Input::IntoSearch => self.go_into_search(),
            Input::Press(target) => {
                self.search_before = None;
                self.pressed(target);
            }
            Input::Point(at) => self.point(at),
            Input::DragStart(field, grip) => {
                self.search_before = None;
                self.drag_start(field, grip);
            }
            Input::DragMove(grip) => self.drag_move(grip),
            Input::DragEnd => self.drag_end(),
            Input::Alt(down) => self.alt(down),
            Input::Tick | Input::Drawn(_) | Input::Answered | Input::Act(_) => {}
        }
        Handled::Used
    }

    /// Does what is left to do, until the engine has to wait or is done.
    fn go_on(&mut self) {
        while self.go_one_step() {}
    }

    /// Does what comes next. False if there is nothing left, or if the panel
    /// has to answer first.
    fn go_one_step(&mut self) -> bool {
        match self.todo.pop() {
            Some(Then::Drawing(state)) => {
                self.todo.push(Then::Drawing(state));
                return false;
            }
            Some(Then::Answer) => {
                self.todo.push(Then::Answer);
                return false;
            }
            Some(then) => self.then(then),
            None => {
                if self.after.is_empty() {
                    self.choose_all();
                    return false;
                }
                // What was put off until the rest is done, oldest first.
                self.put_back();
            }
        }
        true
    }

    /// What was put off comes back, so that the oldest is done first.
    fn put_back(&mut self) {
        while self.put_one_back() {}
    }

    /// Moves the last of what was put off. False if there is none.
    fn put_one_back(&mut self) -> bool {
        match self.after.pop() {
            Some(then) => {
                self.todo.push(then);
                true
            }
            None => false,
        }
    }

    /// One thing that was left to do.
    fn then(&mut self, then: Then) {
        match then {
            Then::Nothing | Then::Drawing(_) | Then::Answer => {}
            Then::KeepSearch(chosen) => self.keep_search(chosen),
            Then::IntoSearch => self.focus_search(),
            Then::RowTold {
                row,
                leads_to,
                to,
                left,
            } => self.row_told(row, leads_to, to, left),
            Then::RowDrawn { row, to, left } => self.row_drawn(row, to, left),
            Then::SearchHome { lost } => self.search_home(lost),
            Then::SearchAgain { had } => self.search_again(had),
            Then::SettingsLeft { said } => self.settings_left(said),
            Then::SettingsTab(tab) => self.settings_tab(tab),
            Then::LogLeft(behind) => self.log_left(behind),
            Then::Saved {
                field,
                place,
                state,
                drawing,
            } => self.saved(field, place, state, drawing),
            Then::Go(goto) => self.go(goto),
            Then::LeadsOn {
                state,
                place,
                drawing,
            } => self.leads_on(state, place, drawing),
            Then::TimeIsUp => self.time_is_up(),
            Then::NextField {
                from,
                drawing,
                forward,
            } => self.next_field(from, drawing, forward),
            Then::CommandLeads {
                state,
                goto,
                done,
                left,
            } => self.command_leads(state, goto, done, left),
            Then::CommandLed { done, left } => self.command_led(done, left),
            Then::Looked {
                state,
                drawing,
                words,
                service,
                bad,
            } => self.looked(state, drawing, words, service, bad),
            Then::PointerOff => self.pointed = None,
            Then::Until(time) => self.time_goes_on(time),
            Then::SayLater(say, tone) => {
                if self.word.is_none() {
                    self.say(say, tone);
                }
            }
            Then::SayNow(say, tone) => self.say(say, tone),
            Then::SayLeft(left) => self.say_left(left),
            Then::Reselect(to) => self.reselect(to),
        }
    }

    /// Tells the panel something.
    fn tell(&mut self, effect: Effect) {
        self.out.push(effect);
    }

    // ---- what is so ----

    /// The panel's fixed facts.
    pub fn panel(&self) -> &Panel {
        &self.panel
    }

    /// The state that is shown.
    pub fn state(&self) -> StateId {
        self.state
    }

    /// The present drawing, with every value as it stands now.
    pub fn view(&self) -> &View {
        &self.view
    }

    /// Is the page folded away?
    pub fn is_shut(&self) -> bool {
        self.shut
    }

    /// The selected row.
    pub fn selected(&self) -> Option<RowId> {
        self.selected
    }

    /// Where the marker is.
    pub fn focus(&self) -> Focus {
        self.focus
    }

    /// The field that has the marker, by its place in the drawing.
    pub fn field_place(&self) -> Option<usize> {
        self.field
    }

    /// The open edit.
    pub fn edit(&self) -> Option<&Edit> {
        match &self.edit {
            Some(e) => Some(e),
            None => None,
        }
    }

    /// The text in the search box and its chosen part.
    pub fn search(&self) -> (&Text, Selection) {
        (&self.search_text, self.search_chosen)
    }

    /// What the panel remembers.
    pub fn memory(&self) -> &Memory {
        &self.memory
    }

    /// The message that stands for a while. The bar may say something more
    /// important meanwhile.
    pub fn message(&self) -> Option<&Word> {
        match &self.word {
            Some(w) => Some(w),
            None => None,
        }
    }

    /// The message that waits until the open question is answered.
    pub fn held_back(&self) -> Option<&Say> {
        match &self.later {
            Some((say, _)) => Some(say),
            None => None,
        }
    }

    /// The seconds left of a countdown.
    pub fn seconds_left(&self) -> Option<u32> {
        match self.counting {
            Some(c) => Some(c.left),
            None => None,
        }
    }

    /// An edit that was changed and waits behind the settings.
    pub fn waiting_edit(&self) -> Option<&Carried> {
        match &self.memory.settings.open {
            Some(c) if c.draft != c.before => Some(c),
            _ => None,
        }
    }

    /// The gesture that goes on.
    pub fn gesture(&self) -> Option<Gesture> {
        self.gesture
    }

    /// An open edit that the open question lies over. `carried` does not name it
    /// while a command has another one in hand.
    pub fn covered(&self) -> Option<&Carried> {
        match &self.behind {
            Some(Behind { open: Some(c), .. }) => Some(c),
            _ => None,
        }
    }

    /// An open edit that is kept somewhere and can still come back: the first of
    /// what is in hand, behind a question, the settings and the log.
    pub fn carried(&self) -> Option<&Carried> {
        if let Some(c) = &self.in_hand {
            return Some(c);
        }
        if let Some(Behind { open: Some(c), .. }) = &self.behind {
            return Some(c);
        }
        if let Some(c) = &self.memory.settings.open {
            return Some(c);
        }
        match &self.memory.log {
            Some(BehindLog { open: Some(c), .. }) => Some(c),
            _ => None,
        }
    }
}
