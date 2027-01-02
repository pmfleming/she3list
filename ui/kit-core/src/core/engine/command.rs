//! Running commands, by key, by Enter or by hand.

use super::{Effect, Engine, Focus, Goto, Label, Left, Say, StateId, Then, Tone};
use crate::core::field::{Value, Zone, copied};
use crate::core::ids::CommandId;
use crate::core::plain::{around, at, is, opposite, place_in};
use crate::core::text::Letter;
use crate::core::view::{Chord, Place, Role};

/// Something a key can reach.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Hit {
    /// A command, by place.
    Command(usize),
    /// A tab, by place.
    Tab(usize),
    /// Try the failed save again.
    Retry,
    /// Drop the failed save.
    Drop,
    /// F1 of the bar.
    Log,
    /// F5 of the bar.
    Look,
}

/// The letter that drops a failed save.
const DROP: Letter = 0x7a;

impl Engine {
    /// What wears this key and can be seen. During a question only the
    /// question counts. Otherwise the order is: list, page, tabs, bar.
    pub(super) fn find_key(&self, key: Chord) -> Option<Hit> {
        if key == Chord::None {
            return None;
        }
        let asks = self.asks();
        if let Some(i) = self.find_command(key, false, asks) {
            return Some(Hit::Command(i));
        }
        if asks {
            return None;
        }
        if self.page_seen() {
            if let Some(i) = self.find_tab(key) {
                return Some(Hit::Tab(i));
            }
        }
        if let Some(i) = self.find_command(key, true, false) {
            return Some(Hit::Command(i));
        }
        match key {
            Chord::F(1) => Some(Hit::Log),
            Chord::F(5) => Some(Hit::Look),
            Chord::Alt(c) if self.offers_retry() => {
                if c == self.panel.retry {
                    Some(Hit::Retry)
                } else if c == DROP {
                    Some(Hit::Drop)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// The first command with this key: those in the bar, or those elsewhere.
    fn find_command(&self, key: Chord, in_bar: bool, in_question: bool) -> Option<usize> {
        let mut i = 0;
        while i < self.view.commands.len() {
            if let Some(c) = self.view.commands.get(i) {
                if c.key == key
                    && self.in_question(c) == in_question
                    && (c.place == Place::Bar) == in_bar
                    && self.command_seen(c, false)
                {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// The first tab with this key.
    fn find_tab(&self, key: Chord) -> Option<usize> {
        let mut i = 0;
        while i < self.view.tabs.len() {
            if let Some(t) = self.view.tabs.get(i) {
                if t.key == key {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Does an open tab of the folded page wear this key?
    pub(super) fn folded_tab(&self, key: Chord) -> bool {
        match self.find_tab(key) {
            Some(i) => match self.view.tabs.get(i) {
                Some(t) => t.asleep.is_none(),
                None => false,
            },
            None => false,
        }
    }

    /// The command on the folded page that wears this key.
    pub(super) fn find_folded(&self, key: Chord) -> Option<usize> {
        let mut i = 0;
        while i < self.view.commands.len() {
            if let Some(c) = self.view.commands.get(i) {
                let on_page = matches!(c.place, Place::Page | Place::Tab(_));
                if c.key == key && on_page && self.command_seen(c, true) {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Runs what a key has reached.
    pub(super) fn run(&mut self, hit: Hit) {
        match hit {
            Hit::Command(i) => self.run_command(i),
            Hit::Tab(i) => self.open_tab(i),
            Hit::Retry => self.retry(),
            Hit::Drop => self.drop_failed(),
            Hit::Log => self.open_log(),
            Hit::Look => self.look_again(None),
        }
    }

    /// Runs a command by name, if it can be seen.
    pub(super) fn run_by_id(&mut self, id: CommandId) {
        if let Some(i) = self.view.command_place(id) {
            self.run_command(i);
        }
    }

    /// Runs the primary.
    pub(super) fn run_primary(&mut self) {
        if let Some(id) = self.primary() {
            self.run_by_id(id);
        }
    }

    /// Says why something sleeps.
    fn say_why(&mut self, why: Option<Label>) {
        if let Some(why) = why {
            self.say(Say::Own(why), Tone::Why);
        }
    }

    /// Runs the command at a place.
    pub(super) fn run_command(&mut self, place: usize) {
        let Some(c) = at(&self.view.commands, place) else {
            return;
        };
        match c.role {
            Role::Settings => {
                self.settings(None);
                return;
            }
            Role::Look => {
                self.look_again(Some(c.id));
                return;
            }
            _ => {}
        }
        if c.asleep {
            self.say_why(c.why);
            self.tell(Effect::Refused(c.id));
            return;
        }
        match c.role {
            Role::ClearSearch if !self.asks() => {
                self.leave();
                self.focus_search();
                self.clear_search();
                return;
            }
            Role::Reveal(field) => {
                self.reveal(place, field);
                return;
            }
            Role::Copy => self.say(Say::Copied, Tone::Ok),
            _ => {}
        }
        if self.asks() && c.primary && self.refuse() {
            return;
        }
        if c.key == Chord::F(5) {
            self.f5(Some(c.id), c.goto, c.done);
            return;
        }
        if c.key == Chord::F(1) && c.goto.is_none() {
            self.open_log();
            return;
        }
        match c.goto {
            Some(goto) => self.lead(Effect::Command { id: c.id, on: None }, goto, c.done),
            None => self.act_at_once(place),
        }
    }

    /// A command that leads to another state. An open edit goes along if that
    /// state is a question; otherwise it is dropped with a word.
    fn lead(&mut self, effect: Effect, goto: Goto, done: Option<Label>) {
        if self.asks() {
            self.edit = None;
        } else {
            self.in_hand = self.grab();
            self.leave();
        }
        let left = self.left_word();
        self.todo.push(Then::CommandLeads {
            state: self.state,
            goto,
            done,
            left,
        });
        self.todo.push(Then::Answer);
        self.tell(effect);
    }

    /// The panel has done its part; unless it went elsewhere, the command
    /// leads on.
    pub(super) fn command_leads(
        &mut self,
        state: StateId,
        goto: Goto,
        done: Option<Label>,
        left: Option<Left>,
    ) {
        self.todo.push(Then::CommandLed { done, left });
        if state == self.state {
            self.go(goto);
        }
    }

    /// The command has led on.
    pub(super) fn command_led(&mut self, done: Option<Label>, left: Option<Left>) {
        self.in_hand = None;
        if let Some(done) = done {
            self.say(Say::Own(done), Tone::Ok);
            if let Some(l) = left {
                if self.carried().is_none() {
                    self.tell(Effect::DraftLost(l.field));
                }
            }
        } else if let Some(l) = left {
            if !self.asks() {
                self.say_left(l);
            }
        }
    }

    /// A command that does its work where it stands.
    fn act_at_once(&mut self, place: usize) {
        let owner = self.owner();
        let Some(c) = at(&self.view.commands, place) else {
            return;
        };
        let id = c.id;
        let on = match c.holding {
            Some(h) => Some(opposite(h.on)),
            None => None,
        };
        if let Some(on) = on {
            self.hold_command(place, on);
            self.memory.press(owner, id, on);
        }
        let says = if is(on, false) { c.done_off } else { c.done };
        if let Some(says) = says {
            self.say(Say::Own(says), Tone::Ok);
        }
        self.todo.push(Then::PointerOff);
        self.todo.push(Then::Answer);
        self.tell(Effect::Command { id, on });
    }

    /// Draws a command that holds as pressed, or as let go.
    pub(super) fn hold_command(&mut self, place: usize, on: bool) {
        if let Some(c) = self.view.commands.get_mut(place) {
            if let Some(h) = &mut c.holding {
                h.on = on;
            }
        }
    }

    /// Shows or hides a secret.
    fn reveal(&mut self, place: usize, field: crate::core::ids::FieldId) {
        let mut on = true;
        if let Some(c) = self.view.commands.get_mut(place) {
            if let Some(h) = &mut c.holding {
                h.on = !h.on;
                on = h.on;
            }
        }
        if self.asks() && !is(self.field_id(), field) {
            if let Some(f) = self.view.field_place(field, true) {
                self.enter(f);
            }
        }
        self.tell(Effect::Reveal(field, on));
    }

    /// F5, from the bar or from the search.
    fn look_again(&mut self, from: Option<CommandId>) {
        let look = self.view.bar.look;
        if look.asleep {
            match (look.why, from) {
                (Some(why), _) => self.say(Say::Own(why), Tone::Why),
                (None, Some(_)) => self.say(Say::StillLooking, Tone::Why),
                (None, None) => {}
            }
            if let Some(id) = from {
                self.tell(Effect::Refused(id));
            }
            return;
        }
        self.f5(None, look.goto, None);
    }

    /// F5 that is awake.
    fn f5(&mut self, id: Option<CommandId>, goto: Option<Goto>, done: Option<Label>) {
        let effect = match id {
            Some(id) => Effect::Command { id, on: None },
            None => Effect::LookAgain,
        };
        let Some(goto) = goto else {
            let service = self.memory.service.is_some();
            let bad = !service && matches!(self.view.bar.tone, Tone::Err | Tone::Warn);
            let words = self.words;
            self.memory.service = None;
            if let Some(done) = done {
                self.say(Say::Own(done), Tone::Ok);
            }
            self.todo.push(Then::Looked {
                state: self.state,
                drawing: self.drawing,
                words,
                service,
                bad,
            });
            self.todo.push(Then::Answer);
            self.tell(effect);
            return;
        };
        if let (Goto::State(state), false) = (goto, self.asks()) {
            if let Some(facts) = self.panel.facts(state) {
                if let Some(service) = facts.laid_over {
                    self.lay_over(state, service);
                    return;
                }
            }
        }
        self.memory.service = None;
        self.lead(effect, goto, done);
    }

    /// The panel has seen F5 and answers by itself. If it said and changed
    /// nothing, the bar does.
    pub(super) fn looked(
        &mut self,
        state: StateId,
        drawing: u32,
        words: u32,
        service: bool,
        bad: bool,
    ) {
        self.pointed = None;
        if state != self.state
            || drawing != self.drawing
            || words != self.words
            || self.memory.service.is_some()
        {
            return;
        }
        if service {
            self.settle(Some(Say::UpToDate), None);
        } else if bad {
            self.say(Say::LookedAgain, Tone::Plain);
        } else {
            self.say(Say::UpToDate, Tone::Ok);
        }
    }

    /// The first field with a failed save.
    pub(super) fn failed_field(&self) -> Option<usize> {
        let mut i = 0;
        while i < self.view.fields.len() {
            if let Some(f) = self.view.fields.get(i) {
                if f.failed.is_some() {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Tries a failed save again.
    fn retry(&mut self) {
        let Some(place) = self.failed_field() else {
            return;
        };
        if let Some(v) = self.wanted_at(place) {
            self.put(place, v);
        }
        self.commit(place);
    }

    /// Drops a failed save, or keeps what somebody else has saved.
    fn drop_failed(&mut self) {
        let Some(place) = self.failed_field() else {
            return;
        };
        let theirs = self.take_theirs(place);
        let kept = theirs.is_some();
        if let Some(v) = theirs {
            self.put(place, v);
        }
        let Some(f) = self.view.fields.get(place) else {
            return;
        };
        let (id, name, zone, value) = (f.id, f.name, f.zone, f.control.value());
        let owner = self.owner_of(zone);
        self.memory.keep(owner, id, value);
        self.todo
            .push(Then::SayNow(says_dropped(kept, name), Tone::Ok));
        self.todo.push(Then::Answer);
        self.tell(if kept {
            Effect::TheirsKept(id)
        } else {
            Effect::Dropped(id)
        });
    }

    /// If a field of the question holds a wrong value, the act is refused and
    /// the marker goes there.
    pub(super) fn refuse(&mut self) -> bool {
        let Some(place) = self.first_invalid() else {
            return false;
        };
        self.edit = None;
        self.enter(place);
        if let Some(f) = self.view.fields.get_mut(place) {
            f.control.edit_invalid_part();
        }
        true
    }

    /// The first field of the question that holds a wrong value.
    fn first_invalid(&self) -> Option<usize> {
        let mut i = 0;
        while i < self.view.fields.len() {
            if self.asks_and_is_invalid(i) {
                return Some(i);
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Opens a tab, or says why it sleeps.
    pub(super) fn open_tab(&mut self, place: usize) {
        let Some(t) = at(&self.view.tabs, place) else {
            return;
        };
        if t.asleep.is_some() {
            self.say_why(t.asleep);
            return;
        }
        self.leave();
        let left = self.left_word();
        if let Some(state) = t.leads_to {
            if let Some(l) = left {
                self.tell(Effect::DraftLost(l.field));
            }
            self.go(Goto::State(state));
            return;
        }
        let owner = self.owner();
        self.memory.keep_tab(owner, t.id);
        self.view.open_tab = Some(t.id);
        if self.focus != Focus::Search {
            if self.first_row().is_some() && !self.in_settings() {
                self.focus_list();
            } else {
                self.focus_first_stop();
            }
        }
        if let Some(l) = left {
            self.todo.push(Then::SayLeft(l));
        }
        self.todo.push(Then::Answer);
        self.tell(Effect::Tab(t.id));
    }

    /// Ctrl+Tab: the next tab that is awake, or the one before.
    pub(super) fn next_tab(&mut self, forward: bool) {
        let awake = if self.page_seen() {
            self.awake_tabs()
        } else {
            Vec::new()
        };
        if awake.len() < 2 {
            if let Some(why) = self.why_a_tab_sleeps() {
                self.say(Say::Own(why), Tone::Why);
                return;
            }
        }
        if awake.is_empty() {
            return;
        }
        let next = next_in_ring(self.open_among(&awake), awake.len(), forward);
        if let Some(place) = at(&awake, next) {
            self.open_tab(place);
        }
    }

    /// The tabs that can be opened, by place.
    fn awake_tabs(&self) -> Vec<usize> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.view.tabs.len() {
            if let Some(t) = self.view.tabs.get(i) {
                if t.asleep.is_none() {
                    out.push(i);
                }
            }
            i = i.saturating_add(1);
        }
        out
    }

    /// Why the first sleeping tab sleeps.
    fn why_a_tab_sleeps(&self) -> Option<Label> {
        let mut i = 0;
        while i < self.view.tabs.len() {
            if let Some(t) = self.view.tabs.get(i) {
                if t.asleep.is_some() {
                    return t.asleep;
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Where the open tab stands among these.
    fn open_among(&self, tabs: &[usize]) -> Option<usize> {
        let Some(id) = self.view.open_tab else {
            return None;
        };
        match self.view.tab_place(id) {
            Some(place) => place_in(tabs, place),
            None => None,
        }
    }

    /// What a failed save had asked for.
    fn wanted_at(&self, place: usize) -> Option<Value> {
        match self.view.fields.get(place) {
            Some(f) => match &f.failed {
                Some(failed) => copied(&failed.wanted),
                None => None,
            },
            None => None,
        }
    }

    /// The failure goes. Gives back what somebody else has saved.
    fn take_theirs(&mut self, place: usize) -> Option<Value> {
        let Some(f) = self.view.fields.get_mut(place) else {
            return None;
        };
        match f.failed.take() {
            Some(failed) => failed.theirs,
            None => None,
        }
    }

    /// Does the field at a place belong to a question, with a wrong value?
    fn asks_and_is_invalid(&self, place: usize) -> bool {
        match self.view.fields.get(place) {
            Some(f) => f.zone == Zone::Question && f.is_invalid(),
            None => false,
        }
    }
}

/// The tab after this one, or the one before. If none is open, "before"
/// leads to the last but one, as in the original.
fn next_in_ring(now: Option<usize>, count: usize, forward: bool) -> usize {
    match now {
        None if !forward => count.saturating_sub(2),
        _ => around(now, count, forward),
    }
}

/// What the bar says when a failed save is dropped, or theirs is kept.
fn says_dropped(kept: bool, name: Label) -> Say {
    if kept {
        Say::TheirsKept
    } else {
        Say::Unchanged(name)
    }
}
