//! Is a microphone open? There is one answer to that, and it is here.
//!
//! What was not told is never called shut. Shutting is about every microphone and is
//! possible whenever one is open or may be; opening is about the one in use only.

use crate::model::{ANSWER_MS, Doing, GUARD_MS, Model, SHOW_MS, UnsureGate, is};
use crate::news::Turn;
use crate::seam::{Kind, Reply, ThingId, Want};
use crate::show::{Why, Word};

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
    /// Which. When all shut, one that was open.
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
    /// Was it to be opened or shut, and nobody knows whether it was?
    fn is_gate_unsure(&self, id: ThingId) -> bool {
        let mut i = 0;
        while i < self.unsure_gates.len() {
            if let Some(unsure) = self.unsure_gates.get(i) {
                if unsure.id == id {
                    return true;
                }
            }
            i = i.saturating_add(1);
        }
        false
    }

    /// Nobody knows any more how this microphone stands. It takes nothing away from what
    /// is in doubt about another one.
    pub(crate) fn note_unsure_gate(&mut self, id: ThingId, open: bool) {
        self.forget_unsure_gate(id);
        self.unsure_gates.push(UnsureGate {
            id,
            open,
            after: self.last_ask,
        });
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
        if self.is_gate_unsure(id) {
            return Gate::Unsure;
        }
        if self.is_opening(id) && self.muted(id) != Some(false) {
            return Gate::Unsure;
        }
        match self.muted(id) {
            Some(true) => Gate::Shut,
            Some(false) => Gate::Open,
            None => Gate::Unsure,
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
        if !self.gates(Gate::Open).is_empty() {
            return Some(true);
        }
        if self.gates(Gate::Unsure).is_empty() {
            Some(false)
        } else {
            None
        }
    }

    /// The next press of the switch shuts, whatever stands there.
    pub fn is_to_shut(&self) -> bool {
        if let Some(turning) = self.turning {
            if turning.open {
                return true;
            }
        }
        !self.gates(Gate::Open).is_empty() || !self.gates(Gate::Unsure).is_empty()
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
                self.note_unsure_gate(before.id, true);
            }
        }
        let first = match self.first_to_shut() {
            Some(id) => Some(id),
            None => self.microphone,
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
            count: self.gates(Gate::Open).len(),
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
                self.look_at_gate(turn);
            }
            Reply::Refused => {
                self.turning = None;
                turn.say(Word::GateRefused(self.name(turning.id), turning.open));
            }
            Reply::Unknown => self.doubt_gate(turn),
        }
    }

    /// No message has shown what was asked of a microphone.
    pub(crate) fn doubt_gate(&mut self, turn: &mut Turn) {
        let Some(turning) = self.turning.take() else {
            return;
        };
        if self.thing(turning.id).is_none() {
            return;
        }
        self.note_unsure_gate(turning.id, turning.open);
        turn.say(Word::GateUnsure(self.name(turning.id), turning.open));
    }

    /// Ends the turning if a message shows it done.
    pub(crate) fn look_at_gate(&mut self, turn: &mut Turn) {
        let Some(turning) = self.turning else {
            return;
        };
        if turning.open {
            if !is(self.microphone, turning.id) {
                self.turning = None;
                turn.say(Word::NothingOpened);
            } else if self.muted(turning.id) == Some(false) {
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
            self.shut = self.now.ms.saturating_add(GUARD_MS);
            turn.say(Word::Shut(self.name(turning.id), turning.count));
        }
    }

    /// The daemon has told of every microphone that it is shut.
    fn are_told_shut(&self) -> bool {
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
