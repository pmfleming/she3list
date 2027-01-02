//! What a panel asks of the engine.

use super::{Effect, Engine, Goto, Label, Memory, Say, StateId, Tone, View};
use crate::core::field::{Field, Value, Zone};
use crate::core::find::{Row, show_all};
use crate::core::input::Act;
use crate::core::memory::Owner;
use crate::core::plain::is;
use crate::core::view::{Command, Place, Service};

impl Engine {
    /// Does what the panel asks.
    pub(super) fn act(&mut self, act: Act) {
        match act {
            Act::Go(goto) => self.go(goto),
            Act::Show(state) => self.show(state),
            Act::Say(say, tone, ms) => self.say_for(say, tone, ms.unwrap_or(super::WORD_MS)),
            Act::Fold(shut) => self.fold(shut),
            Act::Put(id, value) => {
                if let Some(place) = self.view.any_field(id) {
                    self.put(place, value);
                }
            }
            Act::Set(id, value) => {
                if let Some(place) = self.view.any_field(id) {
                    self.put(place, value);
                    if let (Some(value), Some(zone)) = (self.value_at(place), self.zone_at(place)) {
                        let owner = self.owner_of(zone);
                        self.memory.keep(owner, id, value.clone());
                        self.forget_sent(place);
                        if is(self.field, place) {
                            self.mark_typed(false);
                            self.learn(place, value, false);
                        }
                    }
                }
            }
            Act::Remember(row, id, value) => {
                self.memory.keep(Owner::Row(Some(row)), id, value);
            }
            Act::Edit(id, open) => {
                if let Some(place) = self.view.any_field(id) {
                    if open {
                        self.enter(place);
                    } else {
                        // An edit that is open elsewhere is not saved, as in
                        // the original.
                        self.focus_field(Some(place));
                    }
                }
            }
            Act::Save => self.save(),
            Act::Invalid(id, invalid) => {
                if let Some(place) = self.view.any_field(id) {
                    if let Some(f) = self.view.fields.get_mut(place) {
                        f.invalid = invalid;
                    }
                }
            }
            Act::Failed(id, failed) => {
                if let Some(place) = self.view.any_field(id) {
                    if let Some(f) = self.view.fields.get_mut(place) {
                        f.failed = failed;
                    }
                }
            }
            Act::EditPart(id, part) => {
                if let Some(place) = self.view.any_field(id) {
                    if let Some(f) = self.view.fields.get_mut(place) {
                        f.control.edit_part(part);
                    }
                }
            }
            Act::Sleep(id, asleep) => {
                if let Some(place) = self.view.command_place(id) {
                    if let Some(c) = self.view.commands.get_mut(place) {
                        c.asleep = asleep;
                    }
                }
            }
            Act::Tab(id) => {
                if let Some(place) = self.view.tab_place(id) {
                    if let Some(t) = self.view.tabs.get(place) {
                        if t.asleep.is_none() {
                            self.open_tab(place);
                        }
                    }
                }
            }
            Act::Settings(tab) => self.settings(tab),
            Act::Settle(say, rest) => self.settle(say, rest),
            Act::Quiet => self.memory.service = None,
            Act::Forget => {
                self.memory.settings.open = None;
                if let Some(b) = &mut self.behind {
                    b.open = None;
                }
            }
            Act::KeyUsed => {
                if self.has_good_news() {
                    self.word = None;
                }
            }
            Act::Stay => {
                if let Some(g) = &mut self.gesture {
                    g.stay = true;
                }
            }
            Act::Context(context) => self.view.context = context,
            Act::Homes(homes) => self.view.homes = homes,
            Act::Rows(rows) => self.new_rows(rows),
            Act::Follow(view, bar) => self.follow(*view, bar),
            Act::Keep(row) => self.memory.stays = Some(row),
            Act::Again => {
                if is(self.panel.nothing, self.state) && self.memory.searching() {
                    self.look_up();
                }
            }
            Act::Reset => self.reset(),
        }
    }

    /// Forgets everything but the present drawing.
    fn reset(&mut self) {
        self.memory = Memory::new();
        self.back = None;
        self.calm_until = 0;
        self.edit = None;
        self.sent = None;
        self.behind = None;
        self.later = None;
        self.in_hand = None;
        self.gesture = None;
    }

    /// The service is well again: its message goes. A countdown or another
    /// warning keeps the bar.
    pub(super) fn settle(&mut self, say: Option<Say>, rest: Option<Label>) {
        self.memory.service = None;
        let home = self.home();
        if let Some(back) = self.back {
            if self.is_service(back) {
                self.back = Some(home);
            }
        }
        if self.is_service(self.state) {
            self.state = home;
        }
        if self.lent {
            if let Some(rest) = rest {
                self.view.bar.says = rest;
                self.view.bar.at_rest = true;
            }
        }
        self.lent = false;
        if self.laid.is_some() {
            self.laid = None;
            self.view.bar.tone = Tone::Plain;
            self.view.bar.look.asleep = false;
            self.view.bar.look.goto = match self.panel.refresh {
                Some(s) => Some(Goto::State(s)),
                None => None,
            };
        }
        if let Some(say) = say {
            self.say(say, Tone::Ok);
        }
    }

    /// Does this state carry a service message?
    fn is_service(&self, state: StateId) -> bool {
        match self.panel.facts(state) {
            Some(f) => f.service,
            None => false,
        }
    }

    /// F5 on a panel whose message is laid over whatever is open. Only the
    /// bar changes.
    pub(super) fn lay_over(&mut self, state: StateId, service: Service) {
        let in_bar = match self.view.countdown {
            Some(c) => c.in_bar,
            None => false,
        };
        if !in_bar {
            self.laid = None;
            self.view.bar.tone = Tone::Plain;
        }
        self.memory.service = Some(service);
        if self.is_service(self.state) {
            self.state = self.home();
        }
        if self.lent {
            self.view.bar.says = service.says;
        }
        self.lend();
        self.hush();
        self.pointed = None;
        self.tell(Effect::LaidOver(state));
    }

    /// The rows changed where they stand.
    fn new_rows(&mut self, rows: Vec<Row>) {
        self.view.rows = rows;
        show_all(&mut self.view.rows);
        if let Some(id) = self.selected {
            if self.view.row_place(id).is_none() {
                self.selected = None;
            }
        }
        self.sift(true);
    }

    /// All the rest is drawn as it will stand when the open edit is saved.
    /// The open field, saved values, what is on its way, commands that hold
    /// and the choice of row stay.
    fn follow(&mut self, new: View, bar: bool) {
        self.follow_rows(new.rows);
        self.follow_fields(new.fields);
        self.follow_commands(&new.commands, bar);
        if bar {
            self.view.bar.says = new.bar.says;
            self.view.bar.at_rest = new.bar.at_rest;
            self.view.bar.tone = new.bar.tone;
            self.view.bar.holds = new.bar.holds;
            self.view.bar.runs = new.bar.runs;
            self.view.bar.told = new.bar.told;
            self.view.bar.own_keys = new.bar.own_keys;
        }
    }

    /// Rows with the same name take over how they are drawn now.
    fn follow_rows(&mut self, mut new: Vec<Row>) {
        let mut i = 0;
        while i < new.len() {
            if let Some(n) = new.get_mut(i) {
                self.follow_row(n);
            }
            i = i.saturating_add(1);
        }
    }

    /// One row takes over how it is drawn now.
    fn follow_row(&mut self, new: &mut Row) {
        let Some(place) = self.view.row_place(new.id) else {
            return;
        };
        if let Some(r) = self.view.rows.get_mut(place) {
            let (hidden, at) = (r.hidden, r.place);
            core::mem::swap(r, new);
            r.hidden = hidden;
            r.place = at;
        }
    }

    /// Fields on the page take over how they are drawn now, but for the one
    /// that has the marker and those with a saved value.
    fn follow_fields(&mut self, mut new: Vec<Field>) {
        let mut i = 0;
        while i < new.len() {
            if let Some(n) = new.get_mut(i) {
                if n.zone != Zone::Question {
                    if let Some(place) = self.view.field_place(n.id, false) {
                        self.follow_field(place, n);
                    }
                }
            }
            i = i.saturating_add(1);
        }
    }

    /// One field takes over how it is drawn now.
    fn follow_field(&mut self, place: usize, new: &mut Field) {
        if is(self.field, place) {
            self.follow_edit(place, new);
            return;
        }
        if self.memory.value(self.owner(), new.id).is_some() {
            return;
        }
        self.forget_replaced(place, new);
        let refused = self.shows_refused(place, &new.control.value());
        if let Some(f) = self.view.fields.get_mut(place) {
            let editing = f.control.editing();
            let (saving, waits, fresh) = (f.saving, f.waits, f.fresh);
            let good = f.good.take();
            core::mem::swap(f, new);

            f.control.edit_part(editing);
            f.saving = saving;
            f.waits = waits;
            f.fresh = fresh;
            f.good = good;
        }
        if refused {
            self.tell(Effect::DraftLost(new.id));
        }
    }

    /// The field with the marker stays as it is drawn. An edit that is open in it
    /// learns what the field holds now: what was saved, or else what is drawn.
    fn follow_edit(&mut self, place: usize, new: &Field) {
        match self.kept(self.owner(), new.id, self.in_settings()) {
            Some(value) => self.learn(place, value, false),
            None => self.learn(place, new.control.value(), new.mixed),
        }
    }

    /// Does the field at a place still show a value that was refused, and
    /// another one than this?
    fn shows_refused(&self, place: usize, value: &Value) -> bool {
        match self.view.fields.get(place) {
            Some(f) => f.good.is_some() && f.control.value() != *value,
            None => false,
        }
    }

    /// Commands take over how they are drawn now, but for those that hold.
    fn follow_commands(&mut self, new: &[Command], bar: bool) {
        let mut i = 0;
        while i < new.len() {
            if let Some(n) = new.get(i) {
                self.follow_command(*n, bar);
            }
            i = i.saturating_add(1);
        }
    }

    /// One command takes over how it is drawn now.
    fn follow_command(&mut self, new: Command, bar: bool) {
        let follows = match new.place {
            Place::Question => false,
            Place::Bar => bar,
            _ => true,
        };
        if !follows || new.holding.is_some() {
            return;
        }
        let Some(place) = self.view.command_place(new.id) else {
            return;
        };
        if let Some(c) = self.view.commands.get_mut(place) {
            if c.holding.is_none() {
                *c = new;
            }
        }
    }

    /// Does the message tell that something worked?
    fn has_good_news(&self) -> bool {
        match &self.word {
            Some(w) => w.tone == Tone::Ok,
            None => false,
        }
    }
}
