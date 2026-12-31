//! Is a microphone open? There is one answer to that, and it is here.
//!
//! What was not told is never called shut. Shutting is about every microphone and is
//! possible whenever one is open or may be; opening is about the one in use only.

use crate::model::{
    ANSWER_MS, Adrift, Doing, GUARD_MS, Model, NOBODY, SHOW_MS, Thing, UnsureGate, is, is_later,
};
use crate::news::Turn;
use crate::seam::{Kind, Reply, ThingId, Want};
use crate::show::{Why, Word};
use crate::text::{Text, copy, same};

/// How a microphone stands.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Gate {
    /// Who listens to it hears you.
    Open,
    /// Nobody hears you by it.
    Shut,
    /// Nobody knows.
    Unsure,
}

/// A microphone opens, or all of them shut.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Turning {
    /// It opens.
    pub open: bool,
    /// Which. When all shut, one that was open; [`NOBODY`] if that is not kept.
    pub id: ThingId,
    /// So many were open.
    pub count: usize,
    /// The number of the request.
    pub ask: u32,
    /// The daemon says that it is done, but no message has shown it yet.
    pub said: bool,
    /// It has told of the microphones since the request.
    pub told: bool,
    /// When it ends at the latest.
    pub until: u64,
}

impl Model {
    /// It was to be opened or shut, and nobody knows whether it was.
    fn unsure_gate(&self, id: ThingId) -> Option<UnsureGate> {
        let mut i = 0;
        while i < self.unsure_gates.len() {
            if let Some(unsure) = self.unsure_gates.get(i) {
                if unsure.id == id {
                    return Some(*unsure);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// The first microphone that is in doubt because of what was asked of it.
    pub fn first_in_doubt(&self) -> Option<ThingId> {
        let mut i = 0;
        while i < self.unsure_gates.len() {
            if let Some(unsure) = self.unsure_gates.get(i) {
                if self.gate(unsure.id) == Gate::Unsure {
                    return Some(unsure.id);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Nobody knows any more how this microphone stands. It takes nothing away from what
    /// is in doubt about another one, nor from an opening.
    fn note_unsure_gate(&mut self, new: UnsureGate) {
        let mut new = new;
        if let Some(old) = self.unsure_gate(new.id) {
            if is_later(old.after, new.after) {
                new.after = old.after;
            }
            // Whatever becomes of shutting, it may have been opened, or may still be.
            if old.open && (!new.open || old.ask.is_some()) {
                (new.open, new.ask) = (true, old.ask);
            }
        }
        self.forget_unsure_gate(new.id);
        self.unsure_gates.push(new);
    }

    /// Nobody will hear what becomes of this, or it was answered and is not shown.
    pub(crate) fn note_unsure_turning(&mut self, turning: Turning) {
        if turning.id == NOBODY {
            return;
        }
        self.note_unsure_gate(UnsureGate {
            id: turning.id,
            open: turning.open,
            ask: if turning.said {
                None
            } else {
                Some(turning.ask)
            },
            after: self.last_ask,
        });
    }

    /// The microphones have changed. An opening that has no answer yet may still be done:
    /// with today's daemon to whichever is in use by then, else to the one it was asked
    /// for, which may have come back.
    pub(crate) fn note_who_may_open(&mut self) {
        let Some(id) = self.microphone else {
            return;
        };
        let mut found = None;
        let mut i = 0;
        while i < self.adrift.len() {
            if let (Some(adrift), Some(thing)) = (self.adrift.get(i), self.thing(id)) {
                if !self.whole || same(&adrift.key, &thing.told.key) {
                    found = Some((adrift.ask, adrift.after));
                }
            }
            i = i.saturating_add(1);
        }
        if !self.whole {
            let mut i = 0;
            while i < self.unsure_gates.len() {
                if let Some(unsure) = self.unsure_gates.get(i) {
                    if let (true, Some(ask)) = (unsure.open, unsure.ask) {
                        found = Some((ask, unsure.after));
                    }
                }
                i = i.saturating_add(1);
            }
            if let Some(turning) = self.turning {
                if turning.open && !turning.said && turning.id != id {
                    found = Some((turning.ask, turning.ask));
                }
            }
        }
        if let Some((ask, after)) = found {
            self.note_unsure_gate(UnsureGate {
                id,
                open: true,
                ask: Some(ask),
                after,
            });
        }
    }

    /// The daemon has answered something that nobody waits for any more. `false` if that
    /// is not about a microphone.
    pub(crate) fn hear_late(&mut self, ask: u32, reply: Reply) -> bool {
        let asked = self.adrift.len();
        if reply != Reply::Unknown {
            self.end_adrift(ask);
        }
        let mut found = self.adrift.len() < asked;
        let gates = std::mem::take(&mut self.unsure_gates);
        let mut i = 0;
        while i < gates.len() {
            if let Some(unsure) = gates.get(i) {
                let about = unsure.ask == Some(ask);
                found = found || about;
                let new = match reply {
                    Reply::Refused if about => None,
                    // It is told as open already.
                    Reply::Done if about && unsure.open && self.muted(unsure.id) == Some(false) => {
                        None
                    }
                    Reply::Done if about => Some(UnsureGate {
                        ask: None,
                        ..*unsure
                    }),
                    _ => Some(*unsure),
                };
                if let Some(new) = new {
                    self.unsure_gates.push(new);
                }
            }
            i = i.saturating_add(1);
        }
        // Another request may still come to the same one.
        self.note_who_may_open();
        found
    }

    /// Nobody has to wait for this request any more.
    fn end_adrift(&mut self, ask: u32) {
        let mut all = std::mem::take(&mut self.adrift);
        while let Some(adrift) = all.pop() {
            if adrift.ask != ask {
                self.adrift.push(adrift);
            }
        }
    }

    /// The microphone with this key has gone before the request had an answer.
    pub(crate) fn note_adrift(&mut self, key: &Text, ask: u32, after: u32) {
        self.end_adrift(ask);
        self.adrift.push(Adrift {
            key: copy(key),
            ask,
            after,
        });
    }

    /// Everything was read by a request that was made after these.
    pub(crate) fn end_adrift_before(&mut self, ask: u32) {
        let mut all = std::mem::take(&mut self.adrift);
        while let Some(adrift) = all.pop() {
            if !is_later(ask, adrift.after) {
                self.adrift.push(adrift);
            }
        }
    }

    /// The microphone that is being opened has gone. `true` if there was one.
    pub(crate) fn let_opening_go(&mut self, key: &Text) -> bool {
        let Some(turning) = self.turning else {
            return false;
        };
        if !turning.open || self.thing(turning.id).is_some() {
            return false;
        }
        self.turning = None;
        if !turning.said {
            self.note_adrift(key, turning.ask, turning.ask);
        }
        true
    }

    /// Those that were to be opened.
    pub(crate) fn openings_in_doubt(&self) -> Vec<UnsureGate> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.unsure_gates.len() {
            if let Some(unsure) = self.unsure_gates.get(i) {
                if unsure.open {
                    out.push(*unsure);
                }
            }
            i = i.saturating_add(1);
        }
        out
    }

    /// The keys of the microphones that may open at any moment, though they are told as
    /// shut. `things`: those that were there when that began.
    pub(crate) fn may_open(&self, things: &[Thing]) -> Vec<Text> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < things.len() {
            if let Some(thing) = things.get(i) {
                if self.unsure_gate(thing.id).is_some() || self.is_opening(thing.id) {
                    out.push(copy(&thing.told.key));
                }
            }
            i = i.saturating_add(1);
        }
        let mut i = 0;
        while i < self.adrift.len() {
            if let Some(adrift) = self.adrift.get(i) {
                out.push(copy(&adrift.key));
            }
            i = i.saturating_add(1);
        }
        out
    }

    /// It is known again how it stands.
    fn forget_unsure_gate(&mut self, id: ThingId) {
        let mut left = Vec::new();
        let mut i = 0;
        while i < self.unsure_gates.len() {
            if let Some(unsure) = self.unsure_gates.get(i) {
                if unsure.id != id {
                    left.push(*unsure);
                }
            }
            i = i.saturating_add(1);
        }
        self.unsure_gates = left;
    }

    /// Is it being opened? Then it may be open at any moment, before a message says so.
    fn is_opening(&self, id: ThingId) -> bool {
        match self.turning {
            Some(turning) => turning.open && turning.id == id,
            None => false,
        }
    }

    /// How a microphone stands. Not here is not shut either, but nobody asks.
    pub fn gate(&self, id: ThingId) -> Gate {
        let unsure = self.unsure_gate(id);
        match self.muted(id) {
            None => Gate::Unsure,
            Some(true) if unsure.is_some() || self.is_opening(id) => Gate::Unsure,
            Some(true) => Gate::Shut,
            // What was to be opened, and is told as open, is open.
            Some(false) => match unsure {
                Some(unsure) if !unsure.open => Gate::Unsure,
                _ => Gate::Open,
            },
        }
    }

    /// The microphones that stand so.
    pub fn gates(&self, gate: Gate) -> Vec<ThingId> {
        let mut out = Vec::new();
        let all = self.all(Kind::Microphone);
        let mut i = 0;
        while i < all.len() {
            if let Some(id) = all.get(i) {
                if self.gate(*id) == gate {
                    out.push(*id);
                }
            }
            i = i.saturating_add(1);
        }
        out
    }

    /// The switch over the list: is a microphone open? `None` if nobody knows.
    pub fn is_open(&self) -> Option<bool> {
        if self.service == crate::model::Service::New || self.is_down() {
            return None;
        }
        if self.count_open() > 0 {
            return Some(true);
        }
        // One that was to be opened may be among those that are not kept.
        let rest = self.rest.unsure > 0 || self.rest.microphones > 0 && !self.adrift.is_empty();
        if self.gates(Gate::Unsure).is_empty() && !rest {
            Some(false)
        } else {
            None
        }
    }

    /// So many microphones are open, those that are not kept among them.
    pub fn count_open(&self) -> usize {
        self.gates(Gate::Open).len().saturating_add(self.rest.open)
    }

    /// The next press of the switch shuts, whatever stands there.
    pub fn is_to_shut(&self) -> bool {
        if let Some(turning) = self.turning {
            if turning.open {
                return true;
            }
        }
        let rest = self.rest.open > 0 || self.rest.unsure > 0;
        rest || !self.gates(Gate::Open).is_empty() || !self.gates(Gate::Unsure).is_empty()
    }

    /// Why the switch cannot be pressed.
    pub(crate) fn why_not_turn(&self) -> Option<Why> {
        if self.is_deaf() {
            return Some(Why::Down);
        }
        if let Some(turning) = self.turning {
            if !turning.open {
                return Some(Why::Shutting);
            }
        }
        if self.is_to_shut() {
            return None;
        }
        match self.microphone {
            None => Some(Why::NoMicrophone),
            Some(_) => match &self.errand {
                Some(errand) => match errand.doing {
                    Doing::Using(id) | Doing::Music(id)
                        if self.kind(id) == Some(Kind::Microphone) =>
                    {
                        Some(Why::Busy)
                    }
                    _ => None,
                },
                None => None,
            },
        }
    }

    /// One that is open, or else one that may be.
    pub(crate) fn first_to_shut(&self) -> Option<ThingId> {
        match self.gates(Gate::Open).get(0) {
            Some(id) => Some(*id),
            None => match self.gates(Gate::Unsure).get(0) {
                Some(id) => Some(*id),
                None => None,
            },
        }
    }

    /// The switch was pressed, and can be.
    pub(crate) fn turn(&mut self, turn: &mut Turn) {
        self.went = None;
        let shut = self.is_to_shut();
        if !shut && self.now.ms < self.shut {
            self.shut = 0;
            turn.say(Word::Why(Why::ShutJustNow));
            return;
        }
        if let Some(before) = self.turning {
            // An opening that is on its way may still be done, whatever becomes of this.
            if before.open {
                self.note_unsure_turning(before);
            }
        }
        let first = if shut {
            Some(match self.first_to_shut() {
                Some(id) => id,
                None => NOBODY,
            })
        } else {
            self.microphone
        };
        let Some(id) = first else {
            return;
        };
        let ask = if shut {
            self.ask(None, Want::Shut)
        } else {
            self.ask(Some(id), Want::Open)
        };
        self.turning = Some(Turning {
            open: !shut,
            id,
            count: self.count_open(),
            ask: ask.number,
            said: false,
            told: false,
            until: self.now.ms.saturating_add(ANSWER_MS),
        });
        turn.asks.push(ask);
    }

    /// The daemon has answered what was asked of a microphone.
    pub(crate) fn hear_turning(&mut self, reply: Reply, turn: &mut Turn) {
        let Some(turning) = self.turning else {
            return;
        };
        match reply {
            Reply::Done => {
                self.turning = Some(Turning {
                    said: true,
                    until: self.now.ms.saturating_add(SHOW_MS),
                    ..turning
                });
                self.hear_late(turning.ask, reply);
                self.look_at_gate(turn);
            }
            // It was said to be done before. Nobody knows which of the two is true.
            Reply::Refused if turning.said => self.doubt_gate(turn),
            Reply::Refused => {
                self.turning = None;
                self.hear_late(turning.ask, reply);
                turn.say(if turning.open && !is(self.microphone, turning.id) {
                    Word::NothingOpened
                } else {
                    Word::GateRefused(self.name(turning.id), turning.open)
                });
            }
            Reply::Unknown => self.doubt_gate(turn),
        }
    }

    /// No message has shown what was asked of a microphone.
    pub(crate) fn doubt_gate(&mut self, turn: &mut Turn) {
        let Some(turning) = self.turning.take() else {
            return;
        };
        if self.thing(turning.id).is_none() && turning.id != NOBODY {
            return;
        }
        self.note_unsure_turning(turning);
        turn.say(Word::GateUnsure(self.name(turning.id), turning.open));
    }

    /// Ends the turning if a message shows it done.
    pub(crate) fn look_at_gate(&mut self, turn: &mut Turn) {
        let Some(turning) = self.turning else {
            return;
        };
        if turning.open {
            // Not before the answer: if somebody else has opened it, the request is still on
            // its way, and opens it again after it was shut.
            if turning.said && self.muted(turning.id) == Some(false) {
                self.turning = None;
                self.forget_unsure_gate(turning.id);
                let heard = self.listening_to(turning.id).len();
                turn.say(Word::Opened(self.name(turning.id), heard));
            }
        } else if turning.said && turning.told && self.are_told_shut() {
            // Not before the answer: one that was just being opened is told as shut too.
            // Nor by the answer alone: what was told before it may be older than an opening
            // that nobody has confirmed.
            self.turning = None;
            self.unsure_gates = Vec::new();
            self.adrift = Vec::new();
            self.shut = self.now.ms.saturating_add(GUARD_MS);
            turn.say(Word::Shut(self.name(turning.id), turning.count));
        }
    }

    /// The daemon has told of every microphone that it is shut.
    fn are_told_shut(&self) -> bool {
        if self.rest.open > 0 || self.rest.unsure > 0 {
            return false;
        }
        let all = self.all(Kind::Microphone);
        let mut i = 0;
        while i < all.len() {
            if let Some(id) = all.get(i) {
                if self.muted(*id) != Some(true) {
                    return false;
                }
            }
            i = i.saturating_add(1);
        }
        true
    }
}
