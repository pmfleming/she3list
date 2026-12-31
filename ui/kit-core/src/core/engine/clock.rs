//! Time. It comes in as a number and is never asked for.

use super::{ALT_MS, Effect, Engine, Focus, Then, Tone};
use crate::core::memory::OnItsWay;
use crate::core::plain::alike;
use tv_contract::contract;

/// What is due next.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Due {
    /// A queued save has begun.
    Begun,
    /// The save at this place is done.
    Done(usize),
    /// The message goes.
    Word,
    /// A second is over.
    Second,
}

impl Engine {
    /// Alt went down or up.
    pub(super) fn alt(&mut self, down: bool) {
        if !down {
            self.alt_since = None;
        } else if self.alt_since.is_none() {
            self.alt_since = Some(self.now);
        }
    }

    /// Do the keys light up, because Alt has been down for a while?
    pub fn keys_are_lit(&self) -> bool {
        match self.alt_since {
            Some(t) => self.now >= t.saturating_add(ALT_MS),
            None => false,
        }
    }

    /// When the engine wants to be told the time again.
    pub fn next_due(&self) -> Option<u64> {
        let due = match self.due() {
            Some((at, _)) => Some(at),
            None => None,
        };
        match self.alt_since {
            Some(t) if !self.keys_are_lit() => {
                let lit = t.saturating_add(ALT_MS);
                match due {
                    Some(at) if at < lit => Some(at),
                    _ => Some(lit),
                }
            }
            _ => due,
        }
    }

    /// The earliest thing that is due, and when. Nothing is due before now.
    fn due(&self) -> Option<(u64, Due)> {
        let mut best: Option<(u64, Due)> = None;
        if let Some((at, i)) = first_done(&self.memory.busy) {
            best = Some((at, Due::Done(i)));
        }
        if let Some(at) = first_begun(&self.memory.busy) {
            best = earlier(best, at, Due::Begun);
        }
        if let Some(w) = &self.word {
            best = earlier(best, w.until, Due::Word);
        }
        if let Some(c) = &self.counting {
            if !c.ended {
                best = earlier(best, c.next, Due::Second);
            }
        }
        match best {
            Some((at, due)) if at < self.now => Some((self.now, due)),
            other => other,
        }
    }

    /// Time goes on, once everything else is done that was left to do.
    pub(super) fn time_goes_on(&mut self, time: u64) {
        if !self.after.is_empty() {
            self.todo.push(Then::Until(time));
            self.put_back();
            return;
        }
        // What this same piece of time has left unchanged: its message may be
        // gone before anybody has read it, so the panel hears of it.
        if let Some(l) = self.just_left.take() {
            self.tell(Effect::DraftLost(l.field));
        }
        self.choose_all();
        self.until(time);
    }

    /// Time goes on to `time`. What is due happens in its order, each at its
    /// own moment.
    pub(super) fn until(&mut self, time: u64) {
        while self.next_until(time) {}
    }

    /// Lets the next thing happen that is due by `time`. False if there is
    /// none, or if the panel has to hear of it first.
    fn next_until(&mut self, time: u64) -> bool {
        let (at, due) = match self.due() {
            Some((at, due)) if at <= time => (at, due),
            _ => {
                if time > self.now {
                    self.now = time;
                }
                return false;
            }
        };
        self.now = at;
        match due {
            Due::Begun => self.begun(),
            Due::Done(i) => self.end_save(i),
            Due::Word => self.word = None,
            Due::Second => {
                if self.second(time) {
                    // The panel hears of it first, then time goes on.
                    self.todo.push(Then::Until(time));
                    self.todo.push(Then::TimeIsUp);
                    self.todo.push(Then::Answer);
                    self.tell(Effect::TimeUp);
                    return false;
                }
            }
        }
        true
    }

    /// Queued saves whose turn it is now no longer wait.
    fn begun(&mut self) {
        let count = self.memory.busy.len();
        let mut i = 0;
        while i < count {
            self.begin_save(i);
            i = i.saturating_add(1);
        }
    }

    /// Ends the wait of one save if its turn has come.
    fn begin_save(&mut self, i: usize) {
        let Some((owner, field)) = self.whose_turn(i) else {
            return;
        };
        let Some(place) = self.owned_field(owner, field) else {
            return;
        };
        if let Some(f) = self.view.fields.get_mut(place) {
            f.waits = false;
        }
    }

    /// The shown field with this name, if its value belongs to this owner.
    fn owned_field(&self, owner: super::Owner, id: super::FieldId) -> Option<usize> {
        let mut i = 0;
        while i < self.view.fields.len() {
            if let Some(f) = self.view.fields.get(i) {
                if f.id == id && self.owner_of(f.zone) == owner {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// A save is done. The bar says so, unless a question is open or this
    /// field is being edited again.
    fn end_save(&mut self, i: usize) {
        let Some(b) = take_out(&mut self.memory.busy, i) else {
            return;
        };
        let place = self.owned_field(b.owner, b.field);
        if let Some(place) = place {
            if let Some(f) = self.view.fields.get_mut(place) {
                f.saving = false;
                f.waits = false;
            }
        }
        let editing = self.edit.is_some()
            && self.focus == Focus::Field
            && place.is_some()
            && alike(self.field, place);
        if !self.asks() && !editing {
            self.say(b.says, Tone::Ok);
        }
    }

    /// A second of the countdown is over. As many as fit before anything else
    /// is due, and before `time`, go at once. True if none is left.
    fn second(&mut self, time: u64) -> bool {
        let Some(c) = self.counting else {
            return false;
        };
        self.counting = None;
        // What is due at the same moment as a second comes before it.
        let mut limit = time;
        if let Some((at, _)) = self.due() {
            if at <= limit {
                limit = at.saturating_sub(1);
            }
        }
        let more = match limit.saturating_sub(self.now).checked_div(1000) {
            Some(n) if n < (c.left as u64) => n as u32,
            Some(_) => c.left,
            None => 0,
        };
        // At least this one; at most as many as are left.
        let most = if c.left == 0 { 1 } else { c.left };
        let all = more.saturating_add(1);
        let by = if all > most { most } else { all };
        let passed = (by.saturating_sub(1) as u64)
            .checked_mul(1000)
            .unwrap_or(u64::MAX);
        self.now = self.now.saturating_add(passed);
        let left = c.left.saturating_sub(by);
        let ended = left == 0;
        self.counting = Some(super::Counting {
            left,
            next: self.now.saturating_add(1000),
            ended,
        });
        ended
    }

    /// The panel has seen the end of the countdown: a question goes where Esc
    /// would lead.
    pub(super) fn time_is_up(&mut self) {
        if let Some(q) = self.view.question {
            self.go(q.esc);
        }
    }

    /// Whose save this is, if its turn has come just now.
    fn whose_turn(&mut self, i: usize) -> Option<(super::Owner, super::FieldId)> {
        let now = self.now;
        match self.memory.busy.get_mut(i) {
            Some(b) if !b.begun && b.queued_until <= now => {
                b.begun = true;
                Some((b.owner, b.field))
            }
            _ => None,
        }
    }
}

/// Takes one save out of the list; the others keep their order.
#[contract(
    id = "kit.clock.take_out",
    promise = "Taking one save out of the list gives back that save, and the others keep their order.",
    statement = r#"
        ∀ (busy : alloc.vec.Vec core.memory.OnItsWay) (i : Std.Usize),
          ∃ r busy', core.engine.clock.take_out busy i = ok (r, busy') ∧
            r = busy.val[i.val]? ∧ busy'.val = busy.val.eraseIdx i.val
    "#,
    tier = T4,
)]
fn take_out(busy: &mut Vec<OnItsWay>, i: usize) -> Option<OnItsWay> {
    let mut old: Vec<OnItsWay> = Vec::new();
    core::mem::swap(&mut old, busy);
    let mut taken: Option<OnItsWay> = None;
    let mut j = 0;
    while j < old.len() {
        if let Some(slot) = old.get_mut(j) {
            let b = core::mem::replace(slot, OnItsWay::none());
            if j == i {
                taken = Some(b);
            } else {
                busy.push(b);
            }
        }
        j = j.saturating_add(1);
    }
    taken
}

/// The earlier of two; the first one if they are due together.
fn earlier(best: Option<(u64, Due)>, at: u64, due: Due) -> Option<(u64, Due)> {
    match best {
        Some((t, d)) if t <= at => Some((t, d)),
        _ => Some((at, due)),
    }
}

/// The save that is done first, and when. Of two that are done together the
/// one that was asked for first.
fn first_done(busy: &[OnItsWay]) -> Option<(u64, usize)> {
    let mut best: Option<(u64, usize)> = None;
    let mut number: u64 = 0;
    let mut i = 0;
    while i < busy.len() {
        if let Some(b) = busy.get(i) {
            let first = match best {
                Some((at, _)) => b.until < at || (b.until == at && b.number < number),
                None => true,
            };
            if first {
                best = Some((b.until, i));
                number = b.number;
            }
        }
        i = i.saturating_add(1);
    }
    best
}

/// When the next save that is still queued begins.
fn first_begun(busy: &[OnItsWay]) -> Option<u64> {
    let mut best: Option<u64> = None;
    let mut i = 0;
    while i < busy.len() {
        if let Some(b) = busy.get(i) {
            let first = match best {
                Some(at) => b.queued_until < at,
                None => true,
            };
            if !b.begun && first {
                best = Some(b.queued_until);
            }
        }
        i = i.saturating_add(1);
    }
    best
}
