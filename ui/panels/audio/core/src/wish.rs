//! What the owner wants: why it cannot be done now, or what is asked for it.

use crate::level::{MOST, STEP, louder};
use crate::model::{ANSWER_MS, Doing, Errand, Goes, Model, READ_MS, Reading, holds, is};
use crate::news::Turn;
use crate::seam::{Kind, Link, Now, Setting, ThingId, Want};
use crate::show::{Why, Word};
use crate::text::{Text, copy};

/// Something the owner wants. What is about a thing is about the chosen one.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Wish {
    /// Use this device.
    Use,
    /// Take its level into the hand.
    Level,
    /// Choose where this program goes.
    Send,
    /// A step quieter.
    Quieter,
    /// A step louder.
    Louder,
    /// Mute it, or let it sound again.
    Mute,
    /// Open it in the Bluetooth panel.
    Bluetooth,
    /// Back to music quality.
    Music,
    /// Read what was not confirmed.
    Check,
    /// The switch over the list.
    Gate,
    /// Read everything anew.
    Read,
    /// Change a setting to this.
    Set(Setting, bool),
}

impl Model {
    /// Why this cannot be done now. `None` if it can.
    pub fn why(&self, wish: Wish) -> Option<Why> {
        match wish {
            Wish::Read => {
                return if self.reading.is_some() {
                    Some(Why::Reading)
                } else if self.is_lost() {
                    // Later it is what may bring it back.
                    Some(Why::Down)
                } else {
                    None
                };
            }
            Wish::Gate => return self.why_not_turn(),
            _ => {}
        }
        if self.is_deaf() {
            return Some(Why::Down);
        }
        match wish {
            Wish::Check => {
                return if self.reading.is_some() {
                    Some(Why::Reading)
                } else if self.first_in_doubt().is_some() || !self.unsure_levels.is_empty() {
                    None
                } else {
                    Some(Why::NothingUnsure)
                };
            }
            Wish::Set(setting, on) => return self.why_not_set(setting, on),
            Wish::Music => return self.why_not_music(),
            _ => {}
        }
        match self.chosen {
            Some(id) => self.why_not(wish, id),
            None => Some(Why::Nothing),
        }
    }

    /// The same for something that is about one thing.
    pub fn why_not(&self, wish: Wish, id: ThingId) -> Option<Why> {
        if self.is_deaf() {
            return Some(Why::Down);
        }
        let Some(thing) = self.thing(id) else {
            return Some(Why::Nothing);
        };
        let kind = thing.told.kind;
        let busy = if self.errand.is_some() {
            Some(Why::Busy)
        } else {
            None
        };
        match wish {
            Wish::Bluetooth => {
                if kind == Kind::Program {
                    Some(Why::ProgramNoBluetooth)
                } else if thing.told.link != Link::Bluetooth {
                    Some(Why::NotBluetooth)
                } else {
                    None
                }
            }
            Wish::Send => {
                if kind != Kind::Program {
                    Some(Why::OnlyPrograms)
                } else if !self.whole {
                    Some(Why::NotYet)
                } else if !thing.told.plays {
                    Some(Why::OnlyListens)
                } else if self.places().is_empty() {
                    Some(Why::NoOutput)
                } else {
                    busy
                }
            }
            Wish::Use => {
                if kind == Kind::Program {
                    Some(Why::IsProgram)
                } else if self.is_used(id) {
                    Some(Why::InUse)
                } else if !self.whole {
                    Some(Why::NotYet)
                } else if kind == Kind::Microphone
                    && thing.told.pair.is_some()
                    && self.settings.calls == Some(false)
                {
                    Some(Why::CallsOff)
                } else if busy.is_some() {
                    busy
                } else if kind == Kind::Microphone && self.turning.is_some() {
                    Some(Why::Turning)
                } else {
                    None
                }
            }
            Wish::Mute => {
                if kind == Kind::Microphone {
                    Some(Why::IsMicrophone)
                } else if thing.told.muted.is_none() {
                    Some(Why::MuteUnknown)
                } else {
                    busy
                }
            }
            Wish::Level | Wish::Quieter | Wish::Louder => self.why_not_level(wish, id),
            _ => None,
        }
    }

    /// Why the level of a thing cannot be changed.
    fn why_not_level(&self, wish: Wish, id: ThingId) -> Option<Why> {
        if let Some(errand) = &self.errand {
            // It would change the level of the other quality, or a sound that goes away.
            let about = match errand.doing {
                Doing::Muting(other, _) => other == id,
                Doing::Using(_) | Doing::Music(_) | Doing::Setting(Setting::Calls, _) => match self
                    .thing(id)
                {
                    Some(thing) => thing.told.kind == Kind::Output && self.pair(thing).is_some(),
                    None => false,
                },
                _ => false,
            };
            if about {
                return Some(Why::Busy);
            }
        }
        let microphone = self.kind(id) == Some(Kind::Microphone);
        let Some(level) = self.level(id) else {
            return Some(if microphone && !self.whole {
                Why::NoMicrophoneLevel
            } else {
                Why::NoLevel
            });
        };
        if !self.whole && (microphone || !is(self.output, id)) {
            return Some(Why::NotYet);
        }
        if self.is_level_unsure(id) {
            return Some(Why::Unsure);
        }
        // To let it sound again is something to do, unless that is on its way.
        let ends = match self.wait(id) {
            Some(wait) => wait.muted == Some(false),
            None => false,
        };
        let sounds = ends || !self.is_quiet(id);
        if wish == Wish::Quieter && level == 0 {
            Some(Why::AtNothing)
        } else if wish == Wish::Louder && level >= MOST && sounds {
            Some(Why::AtMost)
        } else if wish == Wish::Louder && louder(level, STEP) > self.limit(id) {
            Some(Why::Ahead)
        } else {
            None
        }
    }

    /// Why music quality does not come back.
    fn why_not_music(&self) -> Option<Why> {
        let Some(headset) = self.in_call() else {
            return Some(Why::NoCall);
        };
        if self.other_microphone(headset).is_none() {
            Some(Why::NoOther)
        } else if self.errand.is_some() {
            Some(Why::Busy)
        } else if self.turning.is_some() {
            Some(Why::Turning)
        } else {
            None
        }
    }

    /// Why a setting cannot be changed.
    fn why_not_set(&self, setting: Setting, on: bool) -> Option<Why> {
        match self.setting(setting) {
            None => Some(Why::NotYet),
            Some(is) => {
                if self.errand.is_some() {
                    Some(Why::Busy)
                } else if is == on {
                    Some(Why::Same)
                } else {
                    None
                }
            }
        }
    }

    /// Why a key does nothing at this moment, though it could: something has just changed
    /// by itself, and it may have been meant for what was there before. Said once.
    pub(crate) fn guards(&mut self, wish: Wish) -> Option<Why> {
        let shuts = wish == Wish::Gate && self.is_to_shut();
        let harmless = matches!(wish, Wish::Read | Wish::Check);
        if shuts || harmless || self.now.ms >= self.guard {
            return None;
        }
        self.guard = 0;
        Some(Why::JustChanged)
    }

    /// A press for this did nothing, because its button had just changed: whoever pressed it
    /// reads that now, and the next press is meant for what there is. Says more of the reason,
    /// if more is known.
    pub fn press_was_late(&mut self, now: Now, wish: Option<Wish>) -> Turn {
        let mut turn = self.pass(now);
        let moves = matches!(wish, Some(Wish::Mute | Wish::Quieter | Wish::Louder));
        let why = match (wish, self.chosen) {
            (_, Some(id)) if moves && self.is_hushed(id) => Some(Why::MutedJustNow),
            (Some(Wish::Gate), _) if self.now.ms < self.shut => Some(Why::ShutJustNow),
            _ if self.now.ms < self.guard => Some(Why::JustChanged),
            _ => None,
        };
        self.guard = 0;
        if matches!(wish, Some(Wish::Gate)) {
            self.shut = 0;
        }
        if let Some(why) = why {
            turn.say(Word::Why(why));
        }
        turn
    }

    /// May this be begun now? For what is opened first and done later, such as a level
    /// that is taken into the hand.
    pub fn may(&mut self, now: Now, wish: Wish) -> Turn {
        let mut turn = self.pass(now);
        if let Some(why) = self.guards(wish) {
            turn.say(Word::Why(why));
        } else if let Some(why) = self.why(wish) {
            turn.say(Word::Why(why));
        }
        turn
    }

    /// Does what the owner wants, or says why not.
    pub fn wish(&mut self, now: Now, wish: Wish) -> Turn {
        let mut turn = self.pass(now);
        if let Some(why) = self.guards(wish) {
            turn.say(Word::Why(why));
            return turn;
        }
        if let Some(why) = self.why(wish) {
            turn.say(Word::Why(why));
            return turn;
        }
        match wish {
            // These three are opened by the panel.
            Wish::Level | Wish::Send | Wish::Bluetooth => {}
            Wish::Quieter => self.nudge(false, &mut turn),
            Wish::Louder => self.nudge(true, &mut turn),
            Wish::Mute => self.turn_mute(&mut turn),
            Wish::Gate => self.turn(&mut turn),
            Wish::Read | Wish::Check => {
                let ask = self.ask(None, Want::Read);
                self.reading = Some(Reading {
                    ask: ask.number,
                    told: false,
                    until: self.now.ms.saturating_add(READ_MS),
                });
                turn.asks.push(ask);
            }
            Wish::Set(setting, on) => {
                self.begin_with(
                    None,
                    Vec::new(),
                    Doing::Setting(setting, on),
                    Want::Set(setting, on),
                    &mut turn,
                );
            }
            Wish::Use => {
                if let Some(id) = self.chosen {
                    if self.warns(id, &mut turn) {
                        return turn;
                    }
                    self.begin(id, Doing::Using(id), Want::Use, &mut turn);
                }
            }
            Wish::Music => {
                if let Some(headset) = self.in_call() {
                    if let Some(id) = self.other_microphone(headset) {
                        if self.warns(id, &mut turn) {
                            return turn;
                        }
                        self.begin(id, Doing::Music(id), Want::Use, &mut turn);
                    }
                }
            }
        }
        turn
    }

    /// A headset's microphone takes music quality away. That is said before it is done.
    fn warns(&mut self, id: ThingId, turn: &mut Turn) -> bool {
        let mut headset = None;
        if let Some(thing) = self.thing(id) {
            if thing.told.kind == Kind::Microphone {
                headset = self.pair(thing);
            }
        }
        let Some(headset) = headset else {
            return false;
        };
        if is(self.warned, id) {
            self.warned = None;
            return false;
        }
        self.warned = Some(id);
        let now = !self.listeners().is_empty();
        turn.say(Word::BringsCalls(self.name(headset), now));
        true
    }

    /// Begins something that is about one thing.
    pub(crate) fn begin(&mut self, id: ThingId, doing: Doing, want: Want, turn: &mut Turn) {
        self.begin_with(Some(id), Vec::new(), doing, want, turn);
    }

    fn begin_with(
        &mut self,
        about: Option<ThingId>,
        to: Text,
        doing: Doing,
        want: Want,
        turn: &mut Turn,
    ) {
        let name = match about {
            Some(id) => self.name(id),
            None => Vec::new(),
        };
        let ask = self.ask(about, want);
        self.went = None;
        self.errand = Some(Errand {
            doing,
            name,
            to,
            ask: ask.number,
            said: false,
            until: self.now.ms.saturating_add(ANSWER_MS),
        });
        turn.asks.push(ask);
    }

    // ---- Sending a program ----

    /// Where a program can go: with the sound, to every output, and where it waits to go.
    pub fn goals(&self, id: ThingId) -> Vec<Goes> {
        let mut out = Vec::new();
        out.push(Goes::Follows);
        let outputs = self.places();
        let mut i = 0;
        while i < outputs.len() {
            if let Some(output) = outputs.get(i) {
                out.push(Goes::To(*output));
            }
            i = i.saturating_add(1);
        }
        if let Some(thing) = self.thing(id) {
            // It may be kept where nothing is plugged in, or where nothing is.
            let goes = self.goes(thing);
            let listed = match goes {
                Goes::Follows => true,
                Goes::To(output) => holds(&outputs, output),
                Goes::Away => false,
            };
            if !listed {
                out.push(goes);
            }
        }
        out
    }

    /// Begins to look for another place for the chosen program.
    pub fn take_aim(&mut self) {
        if self.aim.is_none() {
            if let Some(thing) = self.this() {
                self.aim = Some(self.goes(thing));
                self.aim = self.still_a_goal();
            }
        }
    }

    /// Looks at the next goal, or at the one before.
    pub fn move_aim(&mut self, by: Walk) {
        let (Some(id), Some(aim)) = (self.chosen, self.aim) else {
            return;
        };
        let goals = self.goals(id);
        let mut at = 0;
        let mut i = 0;
        while i < goals.len() {
            if let Some(goal) = goals.get(i) {
                if *goal == aim {
                    at = i;
                }
            }
            i = i.saturating_add(1);
        }
        if let Some(goal) = goals.get(walked(at, goals.len(), by)) {
            self.aim = Some(*goal);
        }
    }

    /// The program is sent where the hand is, or stays if that is where it goes already.
    pub fn send_aim(&mut self, now: Now) -> Turn {
        let mut turn = self.pass(now);
        let (Some(goes), Some(id)) = (self.aim.take(), self.chosen) else {
            return turn;
        };
        let same = match self.thing(id) {
            Some(thing) => self.goes(thing) == goes,
            None => true,
        };
        if !same {
            self.send(id, goes, &mut turn);
        }
        turn
    }

    /// A program is pulled onto an output.
    pub fn pull(&mut self, now: Now, program: ThingId, output: ThingId) -> Turn {
        let mut turn = self.pass(now);
        self.send(program, Goes::To(output), &mut turn);
        turn
    }

    fn send(&mut self, id: ThingId, goes: Goes, turn: &mut Turn) {
        if let Some(why) = self.guards(Wish::Send) {
            turn.say(Word::Why(why));
            return;
        }
        if let Some(why) = self.why_not(Wish::Send, id) {
            turn.say(Word::Why(why));
            return;
        }
        let (key, to) = match goes {
            Goes::Follows => (None, Vec::new()),
            Goes::To(output) => match self.thing(output) {
                Some(thing) if thing.told.empty && !self.is_used(output) => {
                    turn.say(Word::Why(Why::EmptySocket));
                    return;
                }
                Some(thing) if thing.told.kind == Kind::Output => {
                    (Some(copy(&thing.told.key)), copy(&thing.told.name))
                }
                // It has gone, or it is nothing that sound comes out of.
                _ => {
                    turn.say(Word::Why(Why::NoOutput));
                    return;
                }
            },
            // It waits already.
            Goes::Away => return,
        };
        let doing = Doing::Sending(id, goes);
        self.begin_with(Some(id), to, doing, Want::Send(key), turn);
    }

    // ---- The programs on the picture ----

    /// The programs on the picture of the chosen device: those that play, or for a
    /// microphone those that listen. None for a program.
    pub fn beside(&self) -> Vec<ThingId> {
        match self.this() {
            Some(thing) => match thing.told.kind {
                Kind::Output => self.players(),
                Kind::Microphone => self.listeners(),
                Kind::Program => Vec::new(),
            },
            None => Vec::new(),
        }
    }

    /// Marks another program on the picture.
    pub fn move_look(&mut self, by: Walk) {
        if !self.whole {
            return;
        }
        let all = self.beside();
        let mut at = 0;
        let mut i = 0;
        while i < all.len() {
            if let Some(id) = all.get(i) {
                if is(self.look, *id) {
                    at = i;
                }
            }
            i = i.saturating_add(1);
        }
        if let Some(id) = all.get(walked(at, all.len(), by)) {
            self.look = Some(*id);
        }
    }
}

/// A key that goes along a column.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Walk {
    /// ↑
    Up,
    /// ↓
    Down,
    /// Home
    First,
    /// End
    Last,
}

/// Where such a key leads.
fn walked(at: usize, count: usize, by: Walk) -> usize {
    let last = count.saturating_sub(1);
    match by {
        Walk::Up => at.saturating_sub(1),
        Walk::Down => {
            if at >= last {
                last
            } else {
                at.saturating_add(1)
            }
        }
        Walk::First => 0,
        Walk::Last => last,
    }
}
