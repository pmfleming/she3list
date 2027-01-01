//! What happens to the record when something is told, or when time passes.

use crate::gate::Gate;
use crate::hand::Hand;
use crate::level::known;
use crate::model::{
    Doing, Errand, GUARD_MS, Goes, HEARD_MS, Heard, Hush, LONGEST_KEY, LOST_MS, Model, NOBODY,
    Reading, Rest, SHOW_MS, Service, Thing, Went, holds, is, is_later, most, place_in, with_key,
    with_some_key,
};
use crate::seam::{Ask, Kind, News, Now, Reply, State, ThingId, Told};
use crate::show::Word;
use crate::text::{Text, copy, same, short_copy};
use crate::twin::{called, called_goal};

/// What follows from something that happened.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Turn {
    /// What is asked of the daemon.
    pub asks: Vec<Ask>,
    /// What there is to say, the most important last.
    pub says: Vec<Word>,
}

impl Turn {
    /// Nothing follows.
    pub fn nothing() -> Turn {
        Turn {
            asks: Vec::new(),
            says: Vec::new(),
        }
    }

    /// Says this too.
    pub(crate) fn say(&mut self, word: Word) {
        self.says.push(word);
    }
}

/// A copy of a key that may not be there. One that is too long belongs to nothing.
fn copy_key(text: &Option<Text>) -> Option<Text> {
    match text {
        Some(text) if text.len() <= LONGEST_KEY => Some(copy(text)),
        _ => None,
    }
}

/// The same where it matters that there was one: what is left of one that is too long
/// belongs to nothing that is kept.
fn cut_key(key: &Text) -> Text {
    if key.len() > LONGEST_KEY {
        short_copy(key)
    } else {
        copy(key)
    }
}

/// Is this the key that is meant, if one is?
fn is_key(meant: &Option<Text>, key: &Text) -> bool {
    match meant {
        Some(meant) => same(meant, key),
        None => false,
    }
}

/// A copy of what was told. Everything has a name from here on.
fn copy_told(told: &Told) -> Told {
    Told {
        kind: told.kind,
        key: copy(&told.key),
        name: called(told),
        full: short_copy(&told.full),
        shape: told.shape,
        link: told.link,
        empty: told.empty && told.kind != Kind::Program,
        level: told.level,
        muted: told.muted,
        pair: copy_key(&told.pair),
        call: told.call,
        plays: told.plays,
        paused: told.paused,
        listens: told.listens,
        at: copy_key(&told.at),
        hears: match &told.hears {
            Some(key) => Some(cut_key(key)),
            None => None,
        },
        goal: match &told.goal {
            Some(goal) => Some(crate::seam::Goal {
                key: cut_key(&goal.key),
                name: called_goal(&goal.key, &goal.name),
            }),
            None => None,
        },
    }
}

/// Who is kept if there is too much of a kind. The first ones before the others.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// The device in use.
    Used,
    /// A microphone that is open, or may be; a program that plays or listens.
    Busy,
    /// Any other.
    Any,
    /// A socket that says that it is empty.
    Empty,
}

/// So many there are.
const STANDINGS: usize = 4;

/// See [`Standing`]. `doubts`: the keys of the microphones that may open.
fn standing(state: &State, doubts: &[Text], told: &Told) -> Standing {
    let used = match told.kind {
        Kind::Output => is_key(&state.output, &told.key),
        Kind::Microphone => is_key(&state.microphone, &told.key),
        Kind::Program => false,
    };
    let busy = match told.kind {
        Kind::Output => false,
        Kind::Microphone => told.muted != Some(true) || has(doubts, &told.key),
        Kind::Program => told.listens || told.plays && !told.paused,
    };
    if used {
        Standing::Used
    } else if busy {
        Standing::Busy
    } else if told.empty && told.kind != Kind::Program {
        Standing::Empty
    } else {
        Standing::Any
    }
}

/// Is this text among these?
fn has(texts: &[Text], text: &Text) -> bool {
    let mut i = 0;
    while i < texts.len() {
        if let Some(one) = texts.get(i) {
            if same(one, text) {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}

/// So many of a kind can be kept of this standing: those before it are there already.
fn room(there: &[Rest; STANDINGS], standing: usize, kind: Kind) -> usize {
    let mut room = most(kind);
    let mut i = 0;
    while i < standing {
        if let Some(there) = there.get(i) {
            room = room.saturating_sub(there.of(kind));
        }
        i = i.saturating_add(1);
    }
    room
}

/// What was there before the daemon told of now.
struct Before {
    things: Vec<Thing>,
    output: Option<ThingId>,
    microphone: Option<ThingId>,
    /// Those that were open.
    open: Vec<ThingId>,
    /// What was not kept.
    rest: Rest,
}

impl Before {
    /// The number that a thing had. A device that is plugged in, or out, comes and goes,
    /// though its socket stays: only while it is in use it is the same.
    fn still(&self, told: &Told, used: bool) -> Option<ThingId> {
        let Some(id) = with_key(&self.things, told.kind, &told.key) else {
            return None;
        };
        let was_used = is(self.output, id) || is(self.microphone, id);
        let empty = match was(self, id) {
            Some(old) => old.told.empty,
            None => told.empty,
        };
        if empty == told.empty || used && was_used {
            Some(id)
        } else {
            None
        }
    }
}

/// How a thing was.
fn was(before: &Before, id: ThingId) -> Option<&Thing> {
    match place_in(&before.things, id) {
        Some(at) => before.things.get(at),
        None => None,
    }
}

impl Model {
    /// Time has passed.
    pub fn pass(&mut self, now: Now) -> Turn {
        let mut turn = Turn::nothing();
        let ms = if now.ms > self.now.ms {
            now.ms
        } else {
            self.now.ms
        };
        self.now = Now { ms, utc: now.utc };
        if let Service::Lost(until) = self.service {
            if ms >= until {
                self.service = Service::Down;
                self.went = None;
                turn.say(Word::Gone);
            }
        }
        if let Some(heard) = self.heard {
            if ms >= heard.until {
                self.heard = None;
            }
        }
        let mut late = false;
        if let Some(errand) = &self.errand {
            late = ms >= errand.until;
        }
        if late {
            if let Some(errand) = self.errand.take() {
                turn.say(Word::NoAnswer(errand.doing, errand.name, errand.to));
            }
        }
        if let Some(reading) = self.reading {
            if ms >= reading.until {
                self.reading = None;
                turn.say(Word::NotRead);
            }
        }
        self.pass_levels(&mut turn);
        if let Some(turning) = self.turning {
            if ms >= turning.until {
                self.doubt_gate(&mut turn);
            }
        }
        turn
    }

    /// The daemon has told something.
    pub fn hear(&mut self, now: Now, news: &News) -> Turn {
        let mut turn = self.pass(now);
        match news {
            News::Told(state) => self.hear_told(state, &mut turn),
            News::Down => self.hear_down(&mut turn),
            News::Answer { ask, reply } => self.hear_answer(*ask, *reply, &mut turn),
            News::Heard(share) => {
                if !self.is_deaf() {
                    self.heard = Some(Heard {
                        share: if *share > 100 { 100 } else { *share },
                        until: self.now.ms.saturating_add(HEARD_MS),
                    });
                }
            }
        }
        self.leave_without_row(&mut turn);
        turn
    }

    /// A microphone in an empty socket has lost its row, because it is known to be shut now.
    /// If it was the chosen one, the panel is where it opens.
    fn leave_without_row(&mut self, turn: &mut Turn) {
        let listed = match self.this() {
            Some(thing) => self.is_listed(thing),
            None => true,
        };
        if !listed {
            self.bring_back(turn);
            let first = self.first_listed();
            self.choose_quietly(first);
            self.guard = self.now.ms.saturating_add(GUARD_MS);
        }
    }

    /// The daemon does not answer any more. What it told last stays for a moment, for it
    /// may only be starting again.
    fn hear_down(&mut self, turn: &mut Turn) {
        match self.service {
            Service::Lost(_) | Service::Down => return,
            Service::New => {
                self.service = Service::Down;
                turn.say(Word::Gone);
                return;
            }
            Service::Well => {}
        }
        self.service = Service::Lost(self.now.ms.saturating_add(LOST_MS));
        if let Some(turning) = self.turning.take() {
            // It may have been done, and may have to be known.
            self.note_unsure_turning(turning);
        }
        self.errand = None;
        self.reading = None;
        self.waits = Vec::new();
        self.hand = None;
        self.aim = None;
        self.heard = None;
    }

    /// Everything is told anew.
    fn hear_told(&mut self, state: &State, turn: &mut Turn) {
        let was = self.service;
        let known_before = was == Service::Well;
        self.service = Service::Well;
        self.whole = state.whole;
        self.settings = state.settings;
        if let Some(reading) = &mut self.reading {
            reading.told = true;
        }
        self.note_told_of_gates();
        let before = Before {
            open: self.gates(Gate::Open),
            rest: self.rest,
            output: self.output,
            microphone: self.microphone,
            things: std::mem::take(&mut self.things),
        };
        self.take_in(state, &before);
        self.find_twins();
        self.output = with_some_key(&self.things, Kind::Output, &state.output);
        self.microphone = with_some_key(&self.things, Kind::Microphone, &state.microphone);
        self.sort();
        if !known_before {
            // What was not known before may have happened long ago. But an opening may
            // still come: the request outlives the connection.
            self.unsure_gates = self.openings_in_doubt();
            self.unsure_levels = Vec::new();
        }
        let stops = self.let_go_of_openings(&before);
        self.look_at_doubts(&before);
        self.note_who_may_open();
        if known_before {
            self.note_what_went(&before);
            self.note_what_came(&before, turn);
            self.guard_changes(&before, turn);
        } else {
            self.went = None;
        }
        if was == Service::Down {
            turn.say(Word::Back);
        }
        self.let_go_of_gone(&before);
        self.choose_after(&before);
        self.look_at_errand(turn);
        self.note_told_of_levels(&before);
        self.look_at_levels(turn);
        self.look_at_hand(turn);
        self.look_at_gate(turn);
        if let Some(name) = stops {
            // What becomes of it is known only from the answer, if at all.
            turn.say(match self.first_in_doubt() {
                Some(id) => Word::GateUnsure(self.name(id), true),
                None => Word::GateUnsure(name, true),
            });
        }
    }

    /// Keeps the things that were told. If there are too many of a kind, those with the
    /// lowest [`Standing`] go first, and of those the last ones. They are only counted.
    fn take_in(&mut self, state: &State, before: &Before) {
        let doubts = self.may_open(&before.things);
        self.rest = Rest::nothing();
        // So many there are of each standing, and so many of them are kept.
        let mut there = [Rest::nothing(); STANDINGS];
        let mut i = 0;
        while i < state.things.len() {
            if let Some(told) = state.things.get(i) {
                if let Some(there) = there.get_mut(standing(state, &doubts, told) as usize) {
                    if told.key.len() <= LONGEST_KEY {
                        there.count(told);
                    }
                }
            }
            i = i.saturating_add(1);
        }
        let mut kept = [Rest::nothing(); STANDINGS];
        let mut i = 0;
        while i < state.things.len() {
            if let Some(told) = state.things.get(i) {
                let standing = standing(state, &doubts, told) as usize;
                let room = room(&there, standing, told.kind);
                let used = standing == Standing::Used as usize;
                if let Some(kept) = kept.get_mut(standing) {
                    if told.key.len() > LONGEST_KEY || kept.of(told.kind) >= room {
                        self.rest.count(told);
                    } else if with_key(&self.things, told.kind, &told.key).is_none() {
                        let id = match before.still(told, used) {
                            Some(id) => id,
                            None => {
                                self.last_thing = self.last_thing.saturating_add(1);
                                ThingId(self.last_thing)
                            }
                        };
                        self.things.push(Thing {
                            id,
                            told: copy_told(told),
                            twin: crate::twin::Twin::Alone,
                        });
                        kept.count(told);
                    }
                }
            }
            i = i.saturating_add(1);
        }
    }

    /// Something is told of a level that was asked for.
    fn note_told_of_levels(&mut self, before: &Before) {
        let mut waits = Vec::new();
        let mut i = 0;
        while i < self.waits.len() {
            if let Some(wait) = self.waits.get(i) {
                let mut told = wait.told;
                if let (Some(old), Some(new)) = (was(before, wait.id), self.thing(wait.id)) {
                    told = told
                        || new.told.level != old.told.level
                        || new.told.muted != old.told.muted;
                }
                waits.push(crate::hand::Wait { told, ..*wait });
            }
            i = i.saturating_add(1);
        }
        self.waits = waits;
    }

    /// The microphones were told since they were asked to shut. While something is in
    /// doubt, what comes from a reading that was asked for before that does not count.
    fn note_told_of_gates(&mut self) {
        let Some(turning) = self.turning else {
            return;
        };
        let mut old = false;
        if let Some(reading) = self.reading {
            let doubts = !self.unsure_gates.is_empty() || !self.adrift.is_empty();
            old = doubts && !is_later(reading.ask, turning.ask);
        }
        self.turning = Some(crate::gate::Turning {
            told: turning.told || !old,
            ..turning
        });
    }

    /// Notes who went, if that was the device in use, or something had to do with it.
    fn note_what_went(&mut self, before: &Before) {
        let earlier = self.went.take();
        let mut i = 0;
        while i < before.things.len() {
            if let Some(old) = before.things.get(i) {
                if old.told.kind != Kind::Program && place_in(&self.things, old.id).is_none() {
                    self.note_went(old, before);
                }
            }
            i = i.saturating_add(1);
        }
        if self.went.is_none() {
            self.went = earlier;
        }
    }

    /// The same for one device.
    fn note_went(&mut self, old: &Thing, before: &Before) {
        let output = is(before.output, old.id);
        let microphone = is(before.microphone, old.id);
        let mut half = false;
        if let Some(errand) = &self.errand {
            half = match errand.doing {
                Doing::Using(id) | Doing::Music(id) | Doing::Muting(id, _) => id == old.id,
                Doing::Sending(_, Goes::To(id)) => id == old.id,
                _ => false,
            };
        }
        let aimed = self.aim == Some(Goes::To(old.id));
        let mut programs: Vec<ThingId> = Vec::new();
        let mut i = 0;
        while i < before.things.len() {
            if let Some(one) = before.things.get(i) {
                let there = with_some_key(&before.things, Kind::Output, &one.told.at);
                if one.told.plays
                    && !one.told.paused
                    && is(there, old.id)
                    && place_in(&self.things, one.id).is_some()
                {
                    programs.push(one.id);
                }
            }
            i = i.saturating_add(1);
        }
        if half {
            self.errand = None;
        }
        if !output && !microphone && !half && !aimed && programs.is_empty() {
            return;
        }
        // A headset has two devices that go at once. It went once, and by its own name.
        if let Some(went) = &mut self.went {
            let pair = match old.told.kind {
                Kind::Microphone => with_some_key(&before.things, Kind::Output, &old.told.pair),
                _ => with_some_key(&before.things, Kind::Microphone, &old.told.pair),
            };
            if let Some(pair) = pair {
                if place_in(&self.things, pair).is_none() {
                    if old.told.kind == Kind::Output {
                        went.name = copy(&old.told.name);
                    }
                    went.output = went.output || output;
                    went.microphone = went.microphone || microphone;
                    went.half = went.half || half;
                    if !programs.is_empty() {
                        went.programs = programs;
                    }
                    self.guard = self.now.ms.saturating_add(GUARD_MS);
                    return;
                }
            }
        }
        self.went = Some(Went {
            name: copy(&old.told.name),
            output,
            microphone,
            programs,
            half: half || aimed,
        });
        self.guard = self.now.ms.saturating_add(GUARD_MS);
    }

    /// Says who came. Its microphone is not named by itself.
    fn note_what_came(&self, before: &Before, turn: &mut Turn) {
        let mut i = 0;
        while i < self.things.len() {
            if let Some(new) = self.things.get(i) {
                let is_new = place_in(&before.things, new.id).is_none();
                let headset = match new.told.kind {
                    Kind::Microphone => self.pair(new),
                    _ => None,
                };
                // If some had no row before, it may be one of those.
                let is_new = is_new && before.rest.of(new.told.kind) == 0;
                let comes = is_new && !new.told.empty && new.told.kind != Kind::Program;

                if comes && headset.is_none() {
                    let shut = match self.pair(new) {
                        Some(id) => self.gate(id) == Gate::Shut,
                        None => false,
                    };
                    turn.say(Word::Came(copy(&new.told.name), shut));
                }
            }
            i = i.saturating_add(1);
        }
    }

    /// Something else has changed what is in use, or what is silent: a key that was meant
    /// for what was there before does nothing.
    fn guard_changes(&mut self, before: &Before, turn: &mut Turn) {
        let until = self.now.ms.saturating_add(GUARD_MS);
        let mut asked = None;
        let mut muting = None;
        if let Some(errand) = &self.errand {
            match errand.doing {
                Doing::Using(id) | Doing::Music(id) => asked = Some(id),
                Doing::Muting(id, _) => muting = Some(id),
                _ => {}
            }
        }
        let output = self.output != before.output && self.output != asked;
        let microphone = self.microphone != before.microphone && self.microphone != asked;
        // Using a headset's microphone can move the sound there too.
        if (output || microphone) && asked.is_none() {
            self.guard = until;
        }
        let mut silenced = None;
        let mut i = 0;
        while i < self.things.len() {
            if let Some(new) = self.things.get(i) {
                if let Some(at) = place_in(&before.things, new.id) {
                    if let Some(old) = before.things.get(at) {
                        let changed = new.told.muted != old.told.muted;
                        let silent = new.told.muted == Some(true);
                        // What Escape brings back was asked for here.
                        let own = match self.wait(new.id) {
                            Some(wait) => wait.silences || wait.muted == Some(true),
                            None => false,
                        };
                        if changed && new.told.kind == Kind::Microphone {
                            if silent && holds(&before.open, new.id) {
                                self.shut = until;
                            }
                            if self.turning.is_none() && asked.is_none() {
                                let name = copy(&new.told.name);
                                match new.told.muted {
                                    Some(true) if self.gate(new.id) == Gate::Shut => {
                                        turn.say(Word::ShutElsewhere(name));
                                    }
                                    Some(false) => turn.say(Word::OpenedElsewhere(name)),
                                    _ => {}
                                }
                            }
                        } else if changed && silent && !is(muting, new.id) && !own {
                            self.hush = Some(Hush { id: new.id, until });
                            if self.is_held(new.id) {
                                silenced = Some(new.id);
                            }
                        }
                    }
                }
            }
            i = i.saturating_add(1);
        }
        if let Some(id) = silenced {
            self.silence_hand(id, turn);
        }
    }

    /// Nothing is held, wanted or doubted of what is not here any more.
    fn let_go_of_gone(&mut self, before: &Before) {
        if let Some(hand) = self.hand {
            let mut gone = true;
            if let Some(thing) = self.thing(hand.id) {
                // Call quality has a level of its own.
                gone = thing.told.call != hand.call || known(thing.told.level).is_none();
            }
            if gone {
                self.hand = None;
            } else if self.wait(hand.id).is_none() {
                self.note_another_hand(hand, before);
            }
        }
        let mut waits = Vec::new();
        let mut i = 0;
        while i < self.waits.len() {
            if let Some(wait) = self.waits.get(i) {
                if place_in(&self.things, wait.id).is_some() {
                    waits.push(*wait);
                }
            }
            i = i.saturating_add(1);
        }
        self.waits = waits;
        self.aim = self.still_a_goal();
        if let Some(id) = self.look {
            if !self.whole || !holds(&self.beside(), id) {
                self.look = None;
            }
        }
        if let Some(id) = self.warned {
            if self.thing(id).is_none() {
                self.warned = None;
            }
        }
        self.shut_the_rest(before);
        let mut ends = false;
        if let Some(errand) = &self.errand {
            ends = match errand.doing {
                Doing::Using(id)
                | Doing::Music(id)
                | Doing::Muting(id, _)
                | Doing::Sending(id, _) => self.thing(id).is_none(),
                Doing::Setting(..) => false,
            };
        }
        if ends {
            self.errand = None;
        }
        if !is_some_and_listens(self) {
            self.heard = None;
        }
    }

    /// Some of the microphones that are being shut may have gone. What is said then is
    /// about the others.
    fn shut_the_rest(&mut self, before: &Before) {
        let Some(turning) = self.turning else {
            return;
        };
        if turning.open {
            return;
        }
        let mut count = turning.count;
        let mut i = 0;
        while i < before.open.len() {
            if let Some(id) = before.open.get(i) {
                if self.thing(*id).is_none() {
                    count = count.saturating_sub(1);
                }
            }
            i = i.saturating_add(1);
        }
        let mut id = Some(turning.id);
        if self.thing(turning.id).is_none() {
            let others = self.all(Kind::Microphone);
            id = match (self.first_to_shut(), others.get(0)) {
                (Some(id), _) => Some(id),
                // It is one that is not kept.
                (None, _) if self.rest.microphones > 0 => Some(NOBODY),
                // They are shut already.
                (None, Some(id)) => Some(*id),
                (None, None) => None,
            };
        }
        self.turning = match id {
            Some(id) => Some(crate::gate::Turning {
                id,
                count,
                ..turning
            }),
            None => None,
        };
    }

    /// The place that is looked at for the chosen program, if it can still go there.
    pub(crate) fn still_a_goal(&self) -> Option<Goes> {
        let (Some(aim), Some(thing)) = (self.aim, self.this()) else {
            return None;
        };
        if !self.whole || thing.told.kind != Kind::Program || !thing.told.plays {
            return None;
        }
        match aim {
            Goes::To(id) if self.kind(id) != Some(Kind::Output) => None,
            Goes::To(id) if self.goes(thing) != aim && !holds(&self.places(), id) => None,
            // The place where it waits to go is where it goes, once that is here.
            Goes::Away => Some(self.goes(thing)),
            _ => Some(aim),
        }
    }

    /// Somebody else has set the level that is in the hand. Escape brings back that one,
    /// and a level that was only taken and not moved yet follows it.
    fn note_another_hand(&mut self, hand: Hand, before: &Before) {
        let Some(at) = place_in(&before.things, hand.id) else {
            return;
        };
        let Some(old) = before.things.get(at) else {
            return;
        };
        let Some(new) = self.thing(hand.id) else {
            return;
        };
        let mut hand = hand;
        if new.told.level != old.told.level {
            if let Some(level) = known(new.told.level) {
                hand.was = level;
                if !hand.moved {
                    hand.level = level;
                }
            }
        }
        if new.told.muted != old.told.muted {
            hand.was_muted = new.told.muted;
        }
        self.hand = Some(hand);
    }

    /// Something is chosen after the things have changed.
    fn choose_after(&mut self, before: &Before) {
        if let Some(thing) = self.this() {
            if self.is_listed(thing) {
                return;
            }
        }
        let mut microphone = false;
        if let Some(chosen) = self.chosen {
            microphone = is(before.microphone, chosen);
        }
        let mut next = if microphone && self.microphone.is_some() {
            self.microphone
        } else {
            self.first()
        };
        if next.is_none() {
            next = match self.listed().get(0) {
                Some(id) => Some(*id),
                None => None,
            };
        }
        if self.chosen.is_some() {
            self.guard = self.now.ms.saturating_add(GUARD_MS);
        }
        self.choose_quietly(next);
    }

    /// Nothing is in doubt of a microphone that has gone, but an opening may still come.
    /// The name of the one that was just being opened.
    fn let_go_of_openings(&mut self, before: &Before) -> Option<Text> {
        let gates = std::mem::take(&mut self.unsure_gates);
        let mut i = 0;
        while i < gates.len() {
            if let Some(unsure) = gates.get(i) {
                match (self.thing(unsure.id), unsure.ask, was(before, unsure.id)) {
                    (None, Some(ask), Some(old)) if unsure.open => {
                        self.note_adrift(&old.told.key, ask, unsure.after);
                    }
                    (None, ..) => {}
                    _ => self.unsure_gates.push(*unsure),
                }
            }
            i = i.saturating_add(1);
        }
        let Some(turning) = self.turning else {
            return None;
        };
        match was(before, turning.id) {
            Some(old) if self.let_opening_go(&old.told.key) => Some(copy(&old.told.name)),
            _ => None,
        }
    }

    /// What was not confirmed may have been told now.
    fn look_at_doubts(&mut self, before: &Before) {
        let mut gates = Vec::new();
        let mut i = 0;
        while i < self.unsure_gates.len() {
            if let Some(unsure) = self.unsure_gates.get(i) {
                let now = self.muted(unsure.id);
                let mut knows = false;
                if unsure.open {
                    // Only that it is open shows it done, and only after the answer: until
                    // then it may be done at any moment.
                    knows = unsure.ask.is_none() && now == Some(false);
                } else if let Some(old) = was(before, unsure.id) {
                    // That it is told again after nobody knew it is no change.
                    let known = now.is_some() && old.told.muted.is_some();
                    knows = known && now != old.told.muted;
                }
                if !knows {
                    gates.push(*unsure);
                }
            }
            i = i.saturating_add(1);
        }
        self.unsure_gates = gates;
        let mut levels = Vec::new();
        let mut i = 0;
        while i < self.unsure_levels.len() {
            if let Some(unsure) = self.unsure_levels.get(i) {
                let now = self.told_level(unsure.id);
                let mut knows = self.thing(unsure.id).is_none() || now == Some(unsure.level);
                if let Some(old) = was(before, unsure.id) {
                    knows = knows || (now.is_some() && now != known(old.told.level));
                }
                if !knows {
                    levels.push(*unsure);
                }
            }
            i = i.saturating_add(1);
        }
        self.unsure_levels = levels;
    }

    /// Something that was asked has an answer.
    fn hear_answer(&mut self, ask: u32, reply: Reply, turn: &mut Turn) {
        if let Some(reading) = self.reading {
            if reading.ask == ask {
                self.reading = None;
                if reply == Reply::Done {
                    turn.say(Word::Read);
                    self.end_doubts(reading, turn);
                } else {
                    turn.say(Word::NotRead);
                }
                return;
            }
        }
        if let Some(turning) = self.turning {
            if turning.ask == ask {
                self.hear_turning(reply, turn);
                return;
            }
        }
        if self.hear_late(ask, reply) {
            return;
        }
        if self.hear_wait(ask, reply, turn) {
            return;
        }
        let mut about = false;
        if let Some(errand) = &self.errand {
            about = errand.ask == ask;
        }
        if !about {
            return;
        }
        match reply {
            Reply::Done => {
                let until = self.now.ms.saturating_add(SHOW_MS);
                if let Some(errand) = &mut self.errand {
                    errand.said = true;
                    errand.until = until;
                }
                self.look_at_errand(turn);
            }
            Reply::Refused | Reply::Unknown => {
                if let Some(errand) = self.errand.take() {
                    let say = match reply {
                        Reply::Refused => Word::NotDone,
                        _ => Word::NoAnswer,
                    };
                    turn.say(say(errand.doing, errand.name, errand.to));
                }
            }
        }
    }

    /// After reading: how it is with what was not confirmed. A reading that was asked for
    /// before something became doubtful may have been told of what was before that.
    fn end_doubts(&mut self, reading: Reading, turn: &mut Turn) {
        if !reading.told {
            return;
        }
        // First of all what is known of the microphones: of a level it is said how its
        // microphone stands.
        let mut read = Turn::nothing();
        self.end_adrift_before(reading.ask);
        let gates = std::mem::take(&mut self.unsure_gates);
        let mut i = 0;
        while i < gates.len() {
            if let Some(unsure) = gates.get(i) {
                if !is_later(reading.ask, unsure.after) {
                    self.unsure_gates.push(*unsure);
                } else {
                    let gate = self.gate(unsure.id);
                    if gate != Gate::Unsure {
                        read.say(Word::GateIs(self.name(unsure.id), gate == Gate::Open));
                    }
                }
            }
            i = i.saturating_add(1);
        }
        let levels = std::mem::take(&mut self.unsure_levels);
        let mut i = 0;
        while i < levels.len() {
            if let Some(unsure) = levels.get(i) {
                if is_later(reading.ask, unsure.after) {
                    self.say_level(unsure.id, false, turn);
                } else {
                    self.unsure_levels.push(*unsure);
                }
            }
            i = i.saturating_add(1);
        }
        turn.says.append(&mut read.says);
    }

    /// Does a message show what is under way as done?
    fn is_shown_done(&self, doing: Doing) -> bool {
        match doing {
            Doing::Using(id) => self.is_used(id),
            Doing::Music(id) => self.is_used(id) && self.in_call().is_none(),
            Doing::Muting(id, muted) => self.muted(id) == Some(muted),
            Doing::Setting(setting, on) => self.setting(setting) == Some(on),
            Doing::Sending(id, goes) => match self.thing(id) {
                Some(thing) => self.goes(thing) == goes,
                None => false,
            },
        }
    }

    /// Ends what is under way if a message shows it done.
    fn look_at_errand(&mut self, turn: &mut Turn) {
        let mut done = false;
        if let Some(errand) = &self.errand {
            done = self.is_shown_done(errand.doing);
        }
        if !done {
            return;
        }
        if let Some(errand) = self.errand.take() {
            self.say_done(errand, turn);
        }
    }

    /// Something that was under way is done.
    fn say_done(&self, errand: Errand, turn: &mut Turn) {
        turn.say(match errand.doing {
            Doing::Using(id) if self.kind(id) == Some(Kind::Microphone) => Word::ListensWith {
                name: errand.name,
                open: self.gate(id) != Gate::Shut,
                call: self.in_call().is_some(),
            },
            Doing::Using(id) => Word::SoundOn {
                name: errand.name,
                level: self.told_level(id),
                muted: self.muted(id) == Some(true),
            },
            Doing::Music(id) => Word::MusicBack(self.gate(id) != Gate::Shut),
            Doing::Muting(id, muted) => Word::Muted {
                name: errand.name,
                muted,
                level: self.told_level(id),
            },
            Doing::Sending(_, goes) => {
                let to = match (goes, self.output) {
                    (Goes::Follows, Some(output)) => self.name(output),
                    _ => errand.to,
                };
                Word::Sent {
                    name: errand.name,
                    to,
                    follows: goes == Goes::Follows,
                }
            }
            Doing::Setting(setting, on) => Word::Setting(setting, on),
        });
    }

    /// The things in the order of their rows: outputs, microphones, programs; of each the
    /// one in use first, then those that were there first.
    fn sort(&mut self) {
        let mut from = 1;
        while from < self.things.len() {
            let mut i = from;
            while i > 0 {
                let before = i.saturating_sub(1);
                let mut swap = false;
                if let (Some(a), Some(b)) = (self.things.get(before), self.things.get(i)) {
                    let (x, y) = (self.rank(a), self.rank(b));
                    swap = y < x || (y == x && b.id.0 < a.id.0);
                }
                if !swap {
                    break;
                }
                self.things.swap(before, i);
                i = before;
            }
            from = from.saturating_add(1);
        }
    }

    fn rank(&self, thing: &Thing) -> u32 {
        let kind = match thing.told.kind {
            Kind::Output => 0,
            Kind::Microphone => 3,
            Kind::Program => 6,
        };
        if self.is_used(thing.id) || thing.told.kind == Kind::Program {
            kind
        } else if thing.told.empty {
            kind.saturating_add(2)
        } else {
            kind.saturating_add(1)
        }
    }

    /// What the panel opens on.
    fn first(&self) -> Option<ThingId> {
        match self.output {
            Some(id) => Some(id),
            None => self.microphone,
        }
    }

    /// Another thing is chosen. Nothing stays in the hand.
    pub fn choose(&mut self, now: Now, id: ThingId) -> Turn {
        let mut turn = self.pass(now);
        let listed = match self.thing(id) {
            Some(thing) => self.is_listed(thing),
            None => false,
        };
        if is(self.chosen, id) || !listed {
            return turn;
        }
        self.bring_back(&mut turn);
        self.choose_quietly(Some(id));
        turn
    }

    /// The same, for the panel itself.
    fn choose_quietly(&mut self, id: Option<ThingId>) {
        self.chosen = id;
        self.hand = None;
        self.aim = None;
        self.look = None;
        self.from = 0;
        self.warned = None;
    }

    /// The panel opens: with the output in use.
    pub fn open(&mut self, now: Now) -> Turn {
        let mut turn = self.pass(now);
        self.bring_back(&mut turn);
        let first = self.first_listed();
        self.choose_quietly(first);
        self.went = None;
        turn
    }

    /// The first thing that is chosen by itself.
    fn first_listed(&self) -> Option<ThingId> {
        match (self.first(), self.listed().get(0)) {
            (Some(id), _) => Some(id),
            (None, Some(id)) => Some(*id),
            (None, None) => None,
        }
    }

    /// The owner wants to see empty sockets, or not. If the chosen one loses its row by
    /// that, the panel is where it opens.
    pub fn show_sockets(&mut self, now: Now, on: bool) -> Turn {
        let mut turn = self.pass(now);
        self.sockets = on;
        turn.say(Word::Sockets(on));
        let listed = match self.this() {
            Some(thing) => self.is_listed(thing),
            None => false,
        };
        if !listed {
            self.bring_back(&mut turn);
            let first = self.first_listed();
            self.choose_quietly(first);
        }
        turn
    }
}

/// Is there anything that could be heard?
fn is_some_and_listens(model: &Model) -> bool {
    match model.microphone {
        Some(id) => !model.listening_to(id).is_empty(),
        None => false,
    }
}
