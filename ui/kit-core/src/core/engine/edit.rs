//! Opening a field, and the ways out of it.

use super::{
    Carried, Edit, Effect, Engine, FieldId, FieldKey, Focus, Goto, Label, Left, SAVE_MS, Say,
    Selection, Sent, StateId, Text, Then, Tone, Value,
};
use crate::core::field::{Control, Field, Took, Zone, copied};
use crate::core::ids::{KindId, OptionId};
use crate::core::memory::OnItsWay;
use crate::core::plain::is;
use crate::core::say::spoken;

impl Engine {
    /// The value of the field at a place.
    pub fn value_at(&self, place: usize) -> Option<Value> {
        match self.view.fields.get(place) {
            Some(f) => Some(f.control.value()),
            None => None,
        }
    }

    /// Has the open edit changed the value?
    pub fn is_changed(&self) -> bool {
        match (&self.edit, self.field) {
            (Some(e), Some(i)) => match self.view.fields.get(i) {
                Some(f) => f.control.value() != e.before,
                None => false,
            },
            _ => false,
        }
    }

    /// Has anything been typed into the open edit?
    pub(super) fn is_typed(&self) -> bool {
        match &self.edit {
            Some(e) => e.typed,
            None => false,
        }
    }

    /// Does the open edit show an old text that nobody typed? News have come, and
    /// the text stayed in sight because it never changes beneath the caret.
    fn is_old(&self) -> bool {
        match (&self.edit, self.field) {
            (Some(e), Some(i)) => match self.view.fields.get(i) {
                Some(f) => {
                    !e.typed && (f.control.value() != e.before || f.mixed != e.mixed.is_some())
                }
                None => false,
            },
            _ => false,
        }
    }

    /// Remembers whether anything was typed into the open edit.
    pub(super) fn mark_typed(&mut self, typed: bool) {
        if let Some(e) = &mut self.edit {
            e.typed = typed;
        }
    }

    /// Gives a field a value, as if it had been typed.
    pub(super) fn put(&mut self, place: usize, value: Value) {
        if is(self.field, place) {
            self.mark_typed(true);
        }
        if let Some(f) = self.view.fields.get_mut(place) {
            f.control.put(value);
            f.mixed = false;
            let effect = Effect::Changed(f.id, f.control.value());
            self.out.push(effect);
        }
    }

    /// Opens a field for editing. A switch only gets the marker. An edit
    /// that is open elsewhere is left first. One that is open here goes on, and so
    /// does one that the panel was told to save and has not answered yet.
    pub(super) fn enter(&mut self, place: usize) -> bool {
        if !self.is_ready(place) {
            return false;
        }
        if self.edit.is_some() {
            if is(self.field, place) {
                self.enter_again(place);
                return true;
            }
            self.leave();
        }
        self.focus = Focus::Field;
        self.field = Some(place);
        self.clear_word();
        let Some(f) = self.view.fields.get_mut(place) else {
            return false;
        };
        if f.control.is_switch() {
            self.edit = None;
            return true;
        }
        f.fresh = true;
        let effect = Effect::Editing(f.id);
        let new = opened(f);
        // A hand that is still down had another edit.
        self.end_gesture();
        self.edit = match self.take_sent(place) {
            Some(edit) => Some(edit),
            None => Some(new),
        };
        self.out.push(effect);
        true
    }

    /// What the hand does from now on, until it lets go, means nothing.
    pub(super) fn end_gesture(&mut self) {
        if let Some(g) = &mut self.gesture {
            g.dead = true;
        }
    }

    /// The edit of a field that the panel was told to save, if it has not answered.
    fn take_sent(&mut self, place: usize) -> Option<Edit> {
        let Some(s) = self.sent.take() else {
            return None;
        };
        if s.place == place {
            return Some(s.edit);
        }
        self.sent = Some(s);
        None
    }

    /// The panel has answered, or it has said by itself what the field holds.
    pub(super) fn forget_sent(&mut self, place: usize) {
        let it = match &self.sent {
            Some(s) => s.place == place,
            None => false,
        };
        if it {
            self.sent = None;
        }
    }

    /// The panel draws this field anew while the marker is elsewhere. If it gets another
    /// value, nothing of an edit that the panel was told to save is in it any more.
    pub(super) fn forget_replaced(&mut self, place: usize, new: &Field) {
        if new.mixed || !self.holds(place, &new.control.value()) {
            self.forget_sent(place);
        }
    }

    /// Opens a field again that is open. What was typed stays typed, and Escape
    /// gives what the field holds, as before. Only the next digit begins a new
    /// number, as in any field that was just opened.
    fn enter_again(&mut self, place: usize) {
        self.focus = Focus::Field;
        self.clear_word();
        if let Some(f) = self.view.fields.get_mut(place) {
            f.fresh = true;
            let effect = Effect::Editing(f.id);
            self.out.push(effect);
        }
    }

    /// An edit that is open in this place gives way to a carried one.
    fn give_way(&mut self, place: usize) {
        // No panel gets here with a save that it has not answered. A new drawing ends that, and
        // one told since then ends first: its `Then::Saved` lies above the return to this place.
        // But `kit.draft.waited` and its like hold for an engine in any state.
        self.sent = None;
        if !is(self.field, place) {
            return;
        }
        if self.is_changed() {
            if let Some(id) = self.field_id() {
                self.tell(Effect::DraftLost(id));
            }
        }
        self.edit = None;
    }

    /// The last message goes, unless it tells what was left unchanged.
    fn clear_word(&mut self) {
        if self.left_word().is_none() {
            self.hush();
        }
    }

    /// Esc: the old value comes back.
    pub(super) fn drop_edit(&mut self) {
        let Some(edit) = self.edit.take() else {
            return;
        };
        self.end_gesture();
        let Some(place) = self.field else {
            return;
        };
        self.give_back(place, edit.before);
        if let Some(f) = self.view.fields.get_mut(place) {
            f.good = None;
            if let Some(value) = edit.mixed {
                f.control.put(value);
                f.mixed = true;
            }
            let effect = Effect::Discarded(f.id);
            self.out.push(effect);
        }
    }

    /// Gives a field the value back that it had before the edit. If what was
    /// typed stays in it all the same, nobody saves it, so the panel hears of
    /// it: the field may not be able to hold the old value any more, or the
    /// edit began with a value that had been refused.
    fn give_back(&mut self, place: usize, before: Value) {
        let Some(f) = self.view.fields.get(place) else {
            return;
        };
        let id = f.id;
        let typed = f.control.value();
        let refused = f.good.is_some();
        let changed = typed != before;
        self.put(place, before);
        if (refused || changed) && self.holds(place, &typed) {
            self.tell(Effect::DraftLost(id));
        }
    }

    /// Is this the value of the field at a place?
    fn holds(&self, place: usize, value: &Value) -> bool {
        match self.view.fields.get(place) {
            Some(f) => f.control.value() == *value,
            None => false,
        }
    }

    /// Leaves an open edit: the old value comes back, and if something else had
    /// been typed the bar says so. In a question everything stays as typed.
    pub(super) fn leave(&mut self) {
        if self.edit.is_none() {
            return;
        }
        if self.asks() {
            self.edit = None;
            return;
        }
        let changed = self.is_changed() && self.is_typed();
        self.drop_edit();
        if changed {
            if let (Some(field), Some(name)) = (self.field_id(), self.field_name(self.field)) {
                let left = Left { field, name };
                self.say(Say::Unchanged(name), Tone::Plain);
                if let Some(w) = &mut self.word {
                    w.left = Some(left);
                }
            }
        }
    }

    /// The name of the field at a place.
    pub(super) fn field_name(&self, place: Option<usize>) -> Option<Label> {
        match place {
            Some(i) => match self.view.fields.get(i) {
                Some(f) => Some(f.name),
                None => None,
            },
            None => None,
        }
    }

    /// What was left unchanged and is still being said.
    pub(super) fn left_word(&self) -> Option<Left> {
        match &self.word {
            Some(w) => w.left,
            None => None,
        }
    }

    /// Its name.
    fn left_name(&self) -> Option<Label> {
        match self.left_word() {
            Some(l) => Some(l.name),
            None => None,
        }
    }

    /// Flips a switch and saves it.
    pub(super) fn flip(&mut self, place: usize) {
        if !self.is_ready(place) {
            return;
        }
        let from = self.field_id();
        let unsaid = self.is_changed() && !self.asks();
        self.leave();
        self.focus_field(Some(place));
        self.hush();
        // The original clears the message it has just made: question 1.
        if let (true, Some(id)) = (unsaid, from) {
            self.tell(Effect::DraftLost(id));
        }
        let now = match self.value_at(place) {
            Some(Value::Switch(on)) => Value::Switch(!on),
            _ => return,
        };
        self.put(place, now);
        if !is(self.zone_at(place), Zone::Question) {
            self.commit(place);
        }
    }

    /// Where the field at a place stands.
    pub(super) fn zone_at(&self, place: usize) -> Option<Zone> {
        match self.view.fields.get(place) {
            Some(f) => Some(f.zone),
            None => None,
        }
    }

    /// Enter: saves the open edit. It stays open if the service is busy. An old
    /// text that nobody typed is not saved: the field shows what it holds now, as
    /// after Escape.
    pub(super) fn save(&mut self) {
        if self.is_old() {
            self.drop_edit();
            return;
        }
        let Some(place) = self.field else {
            return;
        };
        let Some(edit) = &self.edit else {
            return;
        };
        let Some(f) = self.view.fields.get(place) else {
            return;
        };
        if let Some(why) = f.wait {
            if f.control.value() != edit.before && !f.is_invalid() && !self.asks() {
                self.say(Say::Own(why), Tone::Why);
                return;
            }
        }
        let edit = self.edit.take();
        self.commit_from(place, edit);
    }

    /// Saves the value of a field.
    pub(super) fn commit(&mut self, place: usize) {
        self.commit_from(place, None);
    }

    /// Saves the value of a field, which was typed in this edit if it was typed.
    /// Nothing is saved if it is wrong, or a mixed one that was not touched. Only a
    /// saved edit leads to another state.
    fn commit_from(&mut self, place: usize, edit: Option<Edit>) {
        let Some(f) = self.view.fields.get_mut(place) else {
            return;
        };
        if f.mixed {
            return;
        }
        if f.is_invalid() {
            if f.good.is_none() {
                f.good = Some(match edit {
                    Some(e) => e.before,
                    None => f.control.value(),
                });
            }
            let effect = Effect::Invalid(f.id);
            self.out.push(effect);
            self.hush();
            return;
        }
        f.good = None;
        f.failed = None;
        let id = f.id;
        let zone = f.zone;
        let acts = f.acts;
        let edited = edit.is_some();
        let value = f.control.value();
        let owner = self.owner_of(zone);
        if !acts {
            self.memory.keep(owner, id, value.clone());
        } else if let Some(edit) = edit {
            self.sent = Some(Sent { place, edit });
        }
        if self.in_settings() && is(self.panel.only, id) {
            self.memory.only = shown_kind(&value);
            self.sift(true);
        }
        if edited {
            self.will_lead_on(place);
        }
        self.todo.push(Then::Saved {
            field: id,
            place,
            state: self.state,
            drawing: self.drawing,
        });
        self.todo.push(Then::Answer);
        self.tell(Effect::Save(id, value));
    }

    /// How long a new save has to wait for those before it.
    fn queued_for(&self) -> u64 {
        if self.panel.single {
            self.memory.free_at.saturating_sub(self.now)
        } else {
            0
        }
    }

    /// The panel has seen a save: from now on it is on its way.
    pub(super) fn saved(&mut self, id: FieldId, place: usize, state: StateId, drawing: u32) {
        self.forget_sent(place);
        if self.in_settings() && self.panel.hides {
            self.sift(true);
        }
        if state != self.state || drawing != self.drawing {
            return;
        }
        let Some(f) = self.view.fields.get(place) else {
            return;
        };
        if f.id != id || f.acts || f.view_only || f.zone == Zone::Question {
            return;
        }
        let name = f.name;
        let after = self.left_name();
        let says = says_saved(f, after);
        let owner = self.owner();
        let queued = self.queued_for();
        let queued_until = self.now.saturating_add(queued);
        let until = queued_until.saturating_add(SAVE_MS);
        self.memory.free_at = until;
        self.memory.saves = self.memory.saves.saturating_add(1);
        let entry = OnItsWay {
            owner,
            field: id,
            name,
            says,
            until,
            queued_until,
            begun: queued == 0,
            number: self.memory.saves,
        };
        let at = self.memory.busy_place(owner, id);
        put_on_its_way(&mut self.memory.busy, at, entry);
        if let Some(f) = self.view.fields.get_mut(place) {
            f.saving = true;
            f.waits = queued > 0;
        }
    }

    /// If this field leads to another state, that comes once the panel has seen the save.
    fn will_lead_on(&mut self, place: usize) {
        let drawing = self.drawing;
        if let Some(f) = self.view.fields.get(place) {
            if let Some(state) = f.leads_to {
                self.todo.push(Then::LeadsOn {
                    state,
                    place,
                    drawing,
                });
            }
        }
    }

    /// A field whose value was saved leads to another state. If it does something and the
    /// panel has opened it again, the panel cannot take the value, and the engine stays there.
    /// The value of any other field is kept already.
    pub(super) fn leads_on(&mut self, state: StateId, place: usize, drawing: u32) {
        let opened = drawing == self.drawing && self.edit.is_some() && is(self.field, place);
        if opened && self.acts_at(place) {
            return;
        }
        self.go(Goto::State(state));
    }

    /// Tab, after the field before was saved or dropped. It stays at a value that is
    /// wrong, as Enter does; the next one goes on.
    pub(super) fn next_field(&mut self, from: usize, drawing: u32, forward: bool) {
        // A question has opened, or the edit had to stay open.
        if self.asks() || self.edit.is_some() {
            return;
        }
        if drawing == self.drawing && self.is_refused(from) {
            return;
        }
        if let Some(next) = self.step(forward) {
            if next != from || drawing != self.drawing {
                self.enter(next);
            }
        }
    }

    /// Does the field at a place show a value that could not be saved?
    fn is_refused(&self, place: usize) -> bool {
        match self.view.fields.get(place) {
            Some(f) => f.good.is_some() && f.is_invalid(),
            None => false,
        }
    }

    /// A key of a field that is being edited.
    pub(super) fn edit_key(&mut self, place: usize, key: FieldKey, shift: bool) -> bool {
        let Some(f) = self.view.fields.get_mut(place) else {
            return false;
        };
        let mut fresh = f.fresh;
        let took = f.control.key(key, shift, &mut fresh);
        f.fresh = fresh;
        match took {
            Took::Changed => {
                f.mixed = false;
                let effect = Effect::Changed(f.id, f.control.value());
                self.out.push(effect);
                self.mark_typed(true);
                true
            }
            Took::Moved => true,
            Took::Nothing => false,
        }
    }

    /// The text box of the open field was typed into.
    pub(super) fn typed(&mut self, new: Text, at: Selection) {
        if self.edit.is_none() || self.focus != Focus::Field {
            return;
        }
        let Some(place) = self.field else {
            return;
        };
        let Some(f) = self.view.fields.get_mut(place) else {
            return;
        };
        if let Control::Words { text, chosen, .. } = &mut f.control {
            *chosen = at.within(new.len());
            *text = new;
            f.fresh = false;
            let effect = Effect::Changed(f.id, f.control.value());
            self.out.push(effect);
            self.mark_typed(true);
        }
    }

    /// The caret was moved by hand or by key.
    pub(super) fn caret_moved(&mut self, at: Selection) {
        if self.focus == Focus::Search {
            self.search_chosen = at.within(self.search_text.len());
            return;
        }
        if self.edit.is_none() {
            return;
        }
        if let Some(place) = self.field {
            if let Some(f) = self.view.fields.get_mut(place) {
                if let Control::Words { text, chosen, .. } = &mut f.control {
                    *chosen = at.within(text.len());
                    f.fresh = false;
                }
            }
        }
    }

    /// A text that was just opened is chosen as a whole; a note is not.
    pub(super) fn choose_all(&mut self) {
        if self.edit.is_none() || self.focus != Focus::Field {
            return;
        }
        if let Some(place) = self.field {
            if let Some(f) = self.view.fields.get_mut(place) {
                if f.fresh {
                    if let Control::Words { text, chosen, note } = &mut f.control {
                        if !*note {
                            *chosen = Selection::all(text.len());
                            f.fresh = false;
                        }
                    }
                }
            }
        }
    }

    /// The open edit, to be carried over a question or a drawing. Edits
    /// inside a question are not carried.
    pub(super) fn grab(&self) -> Option<Carried> {
        if self.asks() {
            return None;
        }
        let (Some(edit), Some(place)) = (&self.edit, self.field) else {
            return None;
        };
        let Some(f) = self.view.fields.get(place) else {
            return None;
        };
        let chosen = f.control.selection();
        Some(Carried {
            owner: self.owner(),
            field: f.id,
            name: f.name,
            draft: f.control.value(),
            before: edit.before.clone(),
            good: copied(&f.good),
            editing: f.control.editing(),
            fresh: f.fresh && chosen.is_none(),
            mixed: f.mixed,
            typed: edit.typed,
            chosen,
        })
    }

    /// Can a carried edit be opened at a place? Only the same thing gets it
    /// back, and never under an open question, where nobody could see it.
    fn has_room(&self, c: &Carried, place: usize) -> bool {
        !self.asks() && self.owner() == c.owner && self.field_seen(place) && self.is_ready(place)
    }

    /// What Escape shall give when a carried edit is opened again: what its field
    /// holds now. If that is the very text that was typed, nobody can tell news from
    /// a panel that draws what is being typed, and the edit keeps the old value.
    fn before_now(&self, c: &Carried, place: usize) -> Value {
        let now = match &self.edit {
            Some(edit) if is(self.field, place) => edit.before.clone(),
            _ => match self.view.fields.get(place) {
                Some(f) => f.last_good(),
                None => return c.before.clone(),
            },
        };
        if c.typed && now == c.draft {
            c.before.clone()
        } else {
            now
        }
    }

    /// Opens a carried edit again. What was typed comes back. If nothing was, and
    /// the edit has `waited` out of sight, the field shows what it holds now. A text
    /// in sight never changes by itself. Escape gives what the field holds now.
    pub(super) fn resume(&mut self, c: &Carried, waited: bool) -> bool {
        let Some(place) = self.view.any_field(c.field) else {
            return false;
        };
        let before = self.before_now(c, place);
        if !self.has_room(c, place) {
            return false;
        }
        if !c.typed && !c.mixed && c.draft != c.before && (waited || before == c.draft) {
            // News had come before, and the panel was told that the old text stays.
            // That is over: it goes now, or the field holds it again.
            self.tell(Effect::DraftLost(c.field));
        }
        self.give_way(place);
        if !self.enter(place) {
            return false;
        }
        let Some(e) = &mut self.edit else {
            return false;
        };
        e.before = before.clone();
        if !c.mixed {
            if c.typed || !waited {
                self.show_draft(c, place);
            } else {
                self.show_news(place, &before);
            }
        }
        self.mark_typed(c.typed);
        let same = self.holds(place, &c.draft);
        if let Some(f) = self.view.fields.get_mut(place) {
            if c.good.is_some() {
                f.good = Some(before);
            }
            f.control.edit_part(c.editing);
            if same {
                f.fresh = c.fresh;
                if let (Control::Words { text, chosen, .. }, Some(at)) = (&mut f.control, c.chosen)
                {
                    *chosen = at.within(text.len());
                }
            }
        }
        true
    }

    /// What was in a carried edit is in its field again.
    fn show_draft(&mut self, c: &Carried, place: usize) {
        if !self.holds(place, &c.draft) {
            self.put(place, c.draft.clone());
        }
        if let Some(f) = self.view.fields.get_mut(place) {
            f.mixed = false;
        }
    }

    /// Nothing was typed into a carried edit, so its field shows what it holds now.
    fn show_news(&mut self, place: usize, now: &Value) {
        if !self.holds(place, now) {
            self.put(place, now.clone());
        }
    }

    /// The field of the open edit holds this now. The text stays as it is, and
    /// Escape gives the new value. The very text that was typed is no news, as in
    /// `before_now`.
    pub(super) fn learn(&mut self, place: usize, now: Value, mixed: bool) {
        if self.is_typed() && !mixed && self.holds(place, &now) {
            return;
        }
        let Some(e) = &mut self.edit else {
            self.learn_sent(place, now, mixed);
            return;
        };
        e.mixed = if mixed { Some(now.clone()) } else { None };
        e.before = now.clone();
        if let Some(f) = self.view.fields.get_mut(place) {
            if f.good.is_some() {
                f.good = Some(now);
            }
        }
    }

    /// The same for an edit that the panel was told to save and has not answered.
    fn learn_sent(&mut self, place: usize, now: Value, mixed: bool) {
        if !mixed && self.holds(place, &now) {
            return;
        }
        if let Some(s) = &mut self.sent {
            if s.place == place {
                s.edit.mixed = if mixed { Some(now.clone()) } else { None };
                s.edit.before = now;
            }
        }
    }

    /// Resumes a carried edit, or tells the panel that it is gone.
    pub(super) fn resume_or_tell(&mut self, c: &Carried, waited: bool) {
        if !self.resume(c, waited) && c.draft != c.before {
            self.tell(Effect::DraftLost(c.field));
        }
    }
}

/// The edit of a field that was just opened.
fn opened(f: &Field) -> Edit {
    Edit {
        before: f.last_good(),
        mixed: if f.mixed {
            Some(f.control.value())
        } else {
            None
        },
        typed: f.good.is_some(),
    }
}

/// What the list shows, from the value of the field that chooses it.
fn shown_kind(value: &Value) -> Option<KindId> {
    match value {
        Value::Pick(Some(OptionId(n))) if *n != 0 => Some(KindId(*n)),
        _ => None,
    }
}

/// The value of that field, from what the list shows.
pub(super) fn kind_value(only: Option<KindId>) -> Value {
    match only {
        Some(KindId(n)) => Value::Pick(Some(OptionId(n))),
        None => Value::Pick(Some(OptionId(0))),
    }
}

/// What is said once a save is done.
fn says_saved(f: &Field, after: Option<Label>) -> Say {
    if f.secret || f.control.is_note() {
        Say::Saved {
            after,
            name: f.name,
        }
    } else {
        Say::Became {
            after,
            name: f.name,
            value: spoken(f),
        }
    }
}

/// Puts a save into the place of an earlier one of the same field, or at the
/// end.
fn put_on_its_way(busy: &mut Vec<OnItsWay>, place: Option<usize>, entry: OnItsWay) {
    let Some(i) = place else {
        busy.push(entry);
        return;
    };
    if let Some(b) = busy.get_mut(i) {
        *b = entry;
    }
}
