//! A level in the hand, and levels that were asked for.
//!
//! A level is heard while it is moved: every new one is asked for at once. But no second
//! one is sent while an answer is on its way. What the hand wants then is kept, and only
//! the last of it is sent when the answer comes. So the daemon never has a queue, and the
//! last level that was wanted is the last one that is asked for.
//!
//! But a level that is much louder than the last one waits, as one that is typed does,
//! until Enter is pressed or a pull ends: see [`Model::is_leap`]. After a click it waits for
//! Enter or for a second click: see [`Model::lets_go`].
//!
//! Every level that is asked for goes through [`Model::want_level`] or [`Model::goes_on`], and
//! both ask [`Model::may_want`]. A much louder one is asked for only by what [`Cause`] names.

use crate::level::{FINE, LEAP, MOST, STEP, louder, quieter, settable, shorter, typed};
use crate::model::{ANSWER_MS, Doing, Model, SHOW_MS, UnsureLevel};
use crate::news::Turn;
use crate::seam::{Kind, Now, Reply, ThingId, Want};
use crate::show::{Why, Word};
use crate::wish::Wish;

/// The pointer has to be so near to a wave when it takes hold.
pub const NEAR: u32 = 7;
/// Pulled further away than this from every wave, the level is what it was.
pub const AWAY: u32 = 28;
/// So many percent beside the bright wave the hand is on another one: the waves stand 5
/// apart.
pub const BESIDE: i64 = 3;

/// The level for a hand that took hold so far beside it. Towards both ends that gets less,
/// so that every level can be reached.
fn level_beside(at: u32, beside: i64) -> u32 {
    let at = settable(at) as i64;
    let (down, up) = (at.saturating_neg(), (MOST as i64).saturating_sub(at));
    let beside = if beside > up { up } else { beside };
    let beside = if beside < down { down } else { beside };
    let level = at.saturating_sub(beside);
    if level < 0 { 0 } else { settable(level as u32) }
}

/// Who has made what waits in the hand, and what letting go does with it.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum By {
    /// A key, or the pointer before its hold was over. It waits for Enter.
    Key,
    /// The pointer went down there and has pulled nothing. It waits for Enter or for a second
    /// click.
    Click,
    /// The pointer went down there for the second time. Letting go sets it.
    Again,
    /// The pointer has pulled the level there. Letting go sets it.
    Pull,
}

/// Why a level is asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub(crate) enum Cause {
    /// Enter or Tab was pressed.
    Enter,
    /// It was clicked twice.
    Twice,
    /// The pointer lets go of what it has pulled there.
    Pulled,
    /// It was there before, and comes back.
    Before,
    /// Anything else. So it is never much louder than what is heard.
    Move,
}

/// A level in the hand.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Hand {
    /// Of what.
    pub id: ThingId,
    /// The level now.
    pub level: u32,
    /// The one that was there before, or that somebody else has set since.
    pub was: u32,
    /// It was muted before.
    pub was_muted: Option<bool>,
    /// It was in call quality when it was taken. That has a level of its own.
    pub call: bool,
    /// What was typed, or is much louder than what is heard. It counts only with Enter, or
    /// when the pointer lets go.
    pub typed: Option<u32>,
    /// Something was asked for since.
    pub moved: bool,
    /// The pointer took hold so far beside the level. `None` while it does not hold.
    pub beside: Option<i64>,
    /// The pointer went down on this level and has not pulled it yet: it may be a click.
    pub press: Option<u32>,
    /// Who has made what waits.
    pub by: By,
}

/// How the mute is asked for that belongs to a level.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Mutes {
    /// In the same request, or not at all.
    Within,
    /// A daemon that is not whole ends the mute with every step. It is asked for once the
    /// step is done.
    Then,
    /// That is the request on its way.
    Now,
}

/// A level that was asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Wait {
    /// Of what.
    pub id: ThingId,
    /// The level that is wanted.
    pub level: u32,
    /// And whether it shall be muted.
    pub muted: Option<bool>,
    /// One of its requests was to mute it. Until this is over, a mute that is told comes from
    /// here, whatever is wanted by then.
    pub silences: bool,
    /// See [`Mutes`].
    pub mutes: Mutes,
    /// The number of the last request about it.
    pub ask: u32,
    /// The level that request was about.
    pub sent: u32,
    /// It was answered, but no message has shown it yet.
    pub said: bool,
    /// A message has shown a change of it since the first request.
    pub told: bool,
    /// Something else is wanted since that request.
    pub again: bool,
    /// What is wanted has a [`Cause`] to be asked for however loud it is.
    pub(crate) meant: bool,
    /// It is said when it is done.
    pub tells: bool,
    /// When it ends at the latest.
    pub until: u64,
}

/// A key while a level is in the hand.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum LevelKey {
    /// Louder or quieter, by 5% or by 1%.
    Step {
        /// Louder.
        up: bool,
        /// With Shift.
        fine: bool,
    },
    /// 0%.
    Least,
    /// 100%.
    Most,
    /// 0 to 9.
    Digit(u32),
    /// Takes the last digit back.
    Back,
}

/// What the hand says of the fan of waves.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Touch {
    /// The level whose wave is the nearest.
    pub level: u32,
    /// So many pixels away it is.
    pub off: u32,
}

impl Model {
    /// The level that was asked for of a thing.
    pub fn wait(&self, id: ThingId) -> Option<&Wait> {
        let mut i = 0;
        while i < self.waits.len() {
            if let Some(wait) = self.waits.get(i) {
                if wait.id == id {
                    return Some(wait);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Changes what was asked for of a thing, or forgets it.
    pub(crate) fn put_wait(&mut self, id: ThingId, new: Option<Wait>) {
        let mut out: Vec<Wait> = Vec::new();
        let mut i = 0;
        while i < self.waits.len() {
            if let Some(wait) = self.waits.get(i) {
                if wait.id != id {
                    out.push(*wait);
                }
            }
            i = i.saturating_add(1);
        }
        if let Some(new) = new {
            out.push(new);
        }
        self.waits = out;
    }

    /// The one rule of how loud: more than is heard by [`LEAP`] is asked for only if that is
    /// meant.
    fn may_want(&self, id: ThingId, level: u32, cause: Cause) -> bool {
        cause != Cause::Move || level <= self.limit(id)
    }

    /// Wants a level, and perhaps the mute to change with it. One that is much louder without
    /// a cause is not asked for: whoever wants it makes it wait before.
    fn want_level(
        &mut self,
        id: ThingId,
        level: u32,
        muted: Option<bool>,
        tells: bool,
        cause: Cause,
        turn: &mut Turn,
    ) {
        let level = settable(level);
        if !self.may_want(id, level, cause) {
            self.say_level(id, false, turn);
            return;
        }
        let meant = cause != Cause::Move;
        if let Some(wait) = self.wait(id) {
            if !wait.said {
                let new = Wait {
                    level,
                    muted: match muted {
                        Some(muted) => Some(muted),
                        None => wait.muted,
                    },
                    again: true,
                    // What was confirmed is not what is wanted by now.
                    meant,
                    tells,
                    ..*wait
                };
                self.put_wait(id, Some(new));
                return;
            }
        }
        self.send_level(id, level, muted, tells, meant, turn);
    }

    /// What is wanted since a request is asked for, now that this one is over. But somebody else
    /// may have made it much quieter meanwhile. Then it waits in the hand, or is given up, unless
    /// it was confirmed. What the pointer holds it has lost to somebody else before this.
    fn goes_on(&mut self, wait: &Wait, turn: &mut Turn) {
        let id = wait.id;
        self.put_wait(
            id,
            Some(Wait {
                said: true,
                ..*wait
            }),
        );
        let holds = self.is_pulled() && self.is_held(id);
        if wait.meant || holds || self.may_want(id, wait.level, Cause::Move) {
            self.send_level(id, wait.level, wait.muted, wait.tells, wait.meant, turn);
            return;
        }
        let told = self.told_level(id);
        let mut waits = false;
        if let (true, Some(hand), Some(told)) = (self.is_held(id), self.hand, told) {
            waits = hand.moved;
            self.hand = Some(Hand {
                level: if hand.moved { hand.level } else { told },
                was: told,
                ..hand
            });
            self.look_at_hand(turn);
        }
        self.put_wait(id, None);
        if !waits {
            self.say_level(id, false, turn);
        }
    }

    /// Asks for a level now.
    fn send_level(
        &mut self,
        id: ThingId,
        level: u32,
        muted: Option<bool>,
        tells: bool,
        meant: bool,
        turn: &mut Turn,
    ) {
        let mut mutes = Mutes::Within;
        let want = if self.whole {
            Want::Level { to: level, muted }
        } else {
            // It only knows steps, from where it is itself.
            let from = match self.wait(id) {
                Some(wait) => wait.sent,
                None => self.told_level(id).unwrap_or(level),
            };
            if muted == Some(true) {
                mutes = if from == level {
                    Mutes::Now
                } else {
                    Mutes::Then
                };
            }
            match mutes {
                Mutes::Now => Want::Mute(true),
                _ => Want::Step((level as i64).saturating_sub(from as i64)),
            }
        };
        let silenced = match self.wait(id) {
            Some(wait) => wait.silences,
            None => false,
        };
        let ask = self.ask(Some(id), want);
        let wait = Wait {
            id,
            level,
            muted,
            silences: silenced || muted == Some(true),
            mutes,
            ask: ask.number,
            sent: level,
            said: false,
            told: false,
            again: false,
            meant,
            tells,
            until: self.now.ms.saturating_add(ANSWER_MS),
        };
        turn.asks.push(ask);
        self.put_wait(id, Some(wait));
        if self.is_pulled() && self.is_held(id) {
            self.note_own(level);
        }
        self.forget_unsure_level(id);
    }

    /// What was not confirmed of a level is asked for anew.
    fn forget_unsure_level(&mut self, id: ThingId) {
        let mut left = Vec::new();
        let mut i = 0;
        while i < self.unsure_levels.len() {
            if let Some(unsure) = self.unsure_levels.get(i) {
                if unsure.id != id {
                    left.push(*unsure);
                }
            }
            i = i.saturating_add(1);
        }
        self.unsure_levels = left;
    }

    /// Was a level of it asked for, and nobody knows whether it holds?
    pub fn is_level_unsure(&self, id: ThingId) -> bool {
        let mut i = 0;
        while i < self.unsure_levels.len() {
            if let Some(unsure) = self.unsure_levels.get(i) {
                if unsure.id == id {
                    return true;
                }
            }
            i = i.saturating_add(1);
        }
        false
    }

    /// The daemon has answered something that was asked of a level. `false` if it was
    /// something else.
    pub(crate) fn hear_wait(&mut self, ask: u32, reply: Reply, turn: &mut Turn) -> bool {
        let mut found = None;
        let mut i = 0;
        while i < self.waits.len() {
            if let Some(wait) = self.waits.get(i) {
                if wait.ask == ask && !wait.said {
                    found = Some(*wait);
                }
            }
            i = i.saturating_add(1);
        }
        let Some(wait) = found else {
            return false;
        };
        match reply {
            Reply::Done if wait.mutes == Mutes::Then && !wait.again => {
                let ask = self.ask(Some(wait.id), Want::Mute(true));
                let next = Wait {
                    mutes: Mutes::Now,
                    ask: ask.number,
                    until: self.now.ms.saturating_add(ANSWER_MS),
                    ..wait
                };
                turn.asks.push(ask);
                self.put_wait(wait.id, Some(next));
            }
            // Something else is wanted by now, whatever became of the mute.
            _ if wait.mutes == Mutes::Now && wait.again => self.goes_on(&wait, turn),
            Reply::Done => {
                let said = Wait {
                    said: true,
                    until: self.now.ms.saturating_add(SHOW_MS),
                    ..wait
                };
                self.put_wait(wait.id, Some(said));
                if wait.again {
                    self.goes_on(&said, turn);
                } else {
                    self.look_at_levels(turn);
                }
            }
            Reply::Refused if wait.mutes == Mutes::Now => {
                self.put_wait(wait.id, None);
                let doing = Doing::Muting(wait.id, true);
                turn.say(Word::NotDone(doing, self.name(wait.id), Vec::new()));
            }
            Reply::Refused => {
                self.put_wait(wait.id, None);
                self.drop_hand(wait.id);
                let level = self.told_level(wait.id);
                turn.say(Word::LevelRefused(self.name(wait.id), level));
            }
            Reply::Unknown => self.doubt_level(&wait, turn),
        }
        true
    }

    /// Nobody knows whether a level holds.
    fn doubt_level(&mut self, wait: &Wait, turn: &mut Turn) {
        if wait.mutes == Mutes::Now && wait.again {
            // Something else is wanted by now, whatever became of the mute.
            self.goes_on(wait, turn);
            return;
        }
        self.put_wait(wait.id, None);
        if wait.mutes == Mutes::Now {
            // The level holds; the mute may.
            let doing = Doing::Muting(wait.id, true);
            turn.say(Word::NoAnswer(doing, self.name(wait.id), Vec::new()));
            return;
        }
        self.drop_hand(wait.id);
        self.forget_unsure_level(wait.id);
        self.unsure_levels.push(UnsureLevel {
            id: wait.id,
            level: wait.level,
            after: self.last_ask,
        });
        turn.say(Word::LevelUnsure(self.name(wait.id), wait.level));
    }

    /// Levels that took too long.
    pub(crate) fn pass_levels(&mut self, turn: &mut Turn) {
        let mut i = 0;
        let mut late = Vec::new();
        while i < self.waits.len() {
            if let Some(wait) = self.waits.get(i) {
                if self.now.ms >= wait.until {
                    late.push(*wait);
                }
            }
            i = i.saturating_add(1);
        }
        let mut i = 0;
        while i < late.len() {
            if let Some(wait) = late.get(i) {
                self.doubt_level(wait, turn);
            }
            i = i.saturating_add(1);
        }
    }

    /// Ends what a message shows as done.
    pub(crate) fn look_at_levels(&mut self, turn: &mut Turn) {
        let mut done: Vec<Wait> = Vec::new();
        let mut i = 0;
        while i < self.waits.len() {
            if let Some(wait) = self.waits.get(i) {
                if self.is_shown(wait) {
                    done.push(*wait);
                }
            }
            i = i.saturating_add(1);
        }
        let mut i = 0;
        while i < done.len() {
            if let Some(wait) = done.get(i) {
                self.put_wait(wait.id, None);
                // What was told and asked for before this cannot come any more.
                if self.is_held(wait.id) {
                    self.own_levels = vec![wait.level];
                }
                if wait.tells {
                    self.say_level(wait.id, wait.muted == Some(false), turn);
                }
            }
            i = i.saturating_add(1);
        }
    }

    /// Has the daemon told that this holds?
    fn is_shown(&self, wait: &Wait) -> bool {
        if wait.again || !wait.said {
            return false;
        }
        let level = self.told_level(wait.id);
        // The steps of a daemon that is not whole may end elsewhere than they were counted
        // here. But they do something.
        if level != Some(wait.level) && (self.whole || !wait.told) {
            return false;
        }
        match wait.muted {
            Some(muted) => level.is_some() && self.muted(wait.id) == Some(muted),
            None => level.is_some(),
        }
    }

    /// Says how loud something is now.
    pub(crate) fn say_level(&self, id: ThingId, again: bool, turn: &mut Turn) {
        if let Some(level) = self.told_level(id) {
            // Whether a microphone is shut is known to nobody but `gate`.
            let gate = match self.kind(id) {
                Some(Kind::Microphone) => Some(self.gate(id)),
                _ => None,
            };
            turn.say(Word::LevelIs {
                name: self.name(id),
                level,
                muted: self.is_quiet(id),
                gate,
                again: again && gate.is_none(),
            });
        }
    }

    /// Takes the level of the chosen thing into the hand, or says why not. One that is in
    /// the hand already stays there.
    pub fn take(&mut self, now: Now) -> Turn {
        let mut turn = self.pass(now);
        let Some(id) = self.chosen else {
            return turn;
        };
        if self.is_held(id) || self.stops(id, &mut turn) {
            return turn;
        }
        let Some(level) = self.level(id) else {
            return turn;
        };
        let call = match self.thing(id) {
            Some(thing) => thing.told.call,
            None => false,
        };
        self.hand = Some(Hand {
            id,
            level,
            was: level,
            was_muted: self.wanted_mute(id),
            call,
            typed: None,
            moved: false,
            beside: None,
            press: None,
            by: By::Key,
        });
        turn
    }

    /// Says why the hand cannot set this level now, if it cannot: something has just
    /// changed by itself, nobody would hear it, or something else is being done with it.
    fn stops(&mut self, id: ThingId, turn: &mut Turn) -> bool {
        let why = self.what_stops(id);
        if let Some(why) = why {
            turn.say(Word::Why(why));
        }
        why.is_some()
    }

    fn what_stops(&mut self, id: ThingId) -> Option<Why> {
        match self.guards(Wish::Level) {
            Some(why) => Some(why),
            None => self.why_not(Wish::Level, id),
        }
    }

    /// Whether it is muted, or will be once what was asked with its level is done.
    fn wanted_mute(&self, id: ThingId) -> Option<bool> {
        if let Some(wait) = self.wait(id) {
            if wait.muted.is_some() {
                return wait.muted;
            }
        }
        self.muted(id)
    }

    /// Whether moving a level has to end a mute: that of a microphone never does.
    fn ends_mute(&self, id: ThingId) -> Option<bool> {
        if self.kind(id) == Some(Kind::Microphone) {
            return None;
        }
        if self.muted(id) == Some(false) && self.wanted_mute(id) != Some(true) {
            None
        } else {
            Some(false)
        }
    }

    /// What was asked was done, and yet something quieter is told: somebody else has set
    /// that. It is what is heard now.
    fn lowered(&self, id: ThingId) -> Option<u32> {
        match (self.told_level(id), self.wait(id)) {
            (Some(told), Some(wait)) if wait.said && wait.told && told < wait.sent => Some(told),
            _ => None,
        }
    }

    /// The loudest level that is asked for without a word: some more than what was asked
    /// last, or told. What waits for an answer already was meant.
    pub(crate) fn limit(&self, id: ThingId) -> u32 {
        let told = self.told_level(id).unwrap_or(0);
        let (last, meant) = match self.wait(id) {
            Some(wait) if self.lowered(id).is_none() => (wait.sent, wait.level),
            _ => (told, 0),
        };
        let limit = last.saturating_add(LEAP);
        if limit > meant { limit } else { meant }
    }

    /// Something was told while a level is in the hand that it has moved. If somebody else has
    /// made it so much quieter that the level in the hand would be a jump, that waits from now
    /// on, and what is heard is what was told. What the pointer holds it loses, whatever the
    /// other level is.
    pub(crate) fn look_at_hand(&mut self, turn: &mut Turn) {
        let Some(hand) = self.hand else {
            return;
        };
        if hand.beside.is_some() {
            self.look_at_hold(hand.id, turn);
            return;
        }
        if !hand.moved {
            return;
        }
        // What is on its way still counts as heard. What was lowered after the answer is what
        // Escape leaves as it is.
        let lowered = self.lowered(hand.id);
        let heard = match self.wait(hand.id) {
            Some(_) => lowered,
            None => self.told_level(hand.id),
        };
        let Some(level) = heard else {
            return;
        };
        let hand = Hand {
            was: lowered.unwrap_or(hand.was),
            ..hand
        };
        if hand.typed.is_some() {
            self.hand = Some(Hand { level, ..hand });
        } else if hand.level > self.limit(hand.id) {
            let typed = Some(settable(hand.level));
            self.hand = Some(Hand {
                level,
                typed,
                by: By::Key,
                ..hand
            });
        }
    }

    /// What may be told from now on, while the pointer holds the level of this.
    fn begin_hold(&mut self, id: ThingId) {
        self.own_levels = Vec::new();
        if let Some(told) = self.told_level(id) {
            self.note_own(told);
        }
        let sent = match self.wait(id) {
            Some(wait) => Some(wait.sent),
            None => None,
        };
        if let Some(sent) = sent {
            self.note_own(sent);
        }
    }

    /// This level may be told, and comes from nobody else.
    fn note_own(&mut self, level: u32) {
        let mut i = 0;
        while i < self.own_levels.len() {
            if self.own_levels.get(i) == Some(&level) {
                return;
            }
            i = i.saturating_add(1);
        }
        self.own_levels.push(level);
    }

    /// The hold of the pointer ends if somebody else has set the level. The pointer then does
    /// nothing until it takes hold again: what it pulled is not there any more.
    fn look_at_hold(&mut self, id: ThingId, turn: &mut Turn) {
        let Some(level) = self.told_level(id) else {
            return;
        };
        if self.is_own(id, level) {
            return;
        }
        self.take_from_hand(id);
        let name = self.name(id);
        turn.say(Word::LevelElsewhere { name, level });
    }

    /// Somebody else has muted what is in the hand. To go on, or only to let go, would let it
    /// sound again, so the hand is empty from now on. What the keys have only taken stays: it
    /// takes another key to move it.
    pub(crate) fn silence_hand(&mut self, id: ThingId, turn: &mut Turn) {
        let Some(hand) = self.hand else {
            return;
        };
        if hand.beside.is_none() && !hand.moved && hand.typed.is_none() {
            return;
        }
        self.take_from_hand(id);
        turn.say(Word::MutedElsewhere(self.name(id)));
    }

    /// The hand has lost what it held to somebody else. What is on its way may still be done,
    /// and is then told like anything else. Nothing is sent after it.
    fn take_from_hand(&mut self, id: ThingId) {
        self.hand = None;
        self.put_wait(id, None);
        self.own_levels = Vec::new();
    }

    /// Can this level come from what the pointer has asked for? Until the answer a level
    /// between two of those is on the way from one to the other.
    fn is_own(&self, id: ThingId, level: u32) -> bool {
        let (mut least, mut most) = (level, level);
        let mut i = 0;
        while i < self.own_levels.len() {
            if let Some(own) = self.own_levels.get(i) {
                if *own == level {
                    return true;
                }
                least = if *own < least { *own } else { least };
                most = if *own > most { *own } else { most };
            }
            i = i.saturating_add(1);
        }
        match self.wait(id) {
            Some(wait) => !wait.said && least < level && level < most,
            None => false,
        }
    }

    /// Does a level in the hand wait because it is much louder?
    pub fn is_leap(&self) -> bool {
        match &self.hand {
            Some(hand) => match hand.typed {
                Some(typed) => typed > self.limit(hand.id),
                None => false,
            },
            None => false,
        }
    }

    /// The hand moves the level.
    fn move_to(&mut self, level: u32, turn: &mut Turn) {
        let Some(hand) = self.hand else {
            return;
        };
        let level = settable(level);
        if !self.may_want(hand.id, level, Cause::Move) {
            let typed = Some(level);
            self.hand = Some(Hand { typed, ..hand });
            return;
        }
        if level == hand.level && hand.typed.is_none() && !self.is_quiet(hand.id) {
            return;
        }
        let muted = self.ends_mute(hand.id);
        let asks = level != hand.level || muted.is_some();
        self.hand = Some(Hand {
            level,
            typed: None,
            moved: hand.moved || asks,
            ..hand
        });
        self.went = None;
        if asks {
            self.want_level(hand.id, level, muted, false, Cause::Move, turn);
        }
    }

    /// Is it an output or a program that is muted?
    pub fn is_quiet(&self, id: ThingId) -> bool {
        self.kind(id) != Some(Kind::Microphone) && self.muted(id) == Some(true)
    }

    /// A key while the level is in the hand.
    pub fn level_key(&mut self, now: Now, key: LevelKey) -> Turn {
        let mut turn = self.pass(now);
        self.press(key, &mut turn);
        turn
    }

    fn press(&mut self, key: LevelKey, turn: &mut Turn) {
        let Some(hand) = self.hand else {
            return;
        };
        if self.stops(hand.id, turn) {
            return;
        }
        let types = matches!(key, LevelKey::Digit(_) | LevelKey::Back);
        let jumps = matches!(key, LevelKey::Least | LevelKey::Most);
        if !self.whole && (types || jumps) {
            turn.say(Word::Why(Why::OnlySteps));
            return;
        }
        if self.is_hushed(hand.id) {
            turn.say(Word::Why(Why::MutedJustNow));
            return;
        }
        // What waits then is what the key has made of it. A pointer that is down has still
        // not pulled it.
        let hand = Hand {
            by: By::Key,
            ..hand
        };
        self.hand = Some(hand);
        let from = match hand.typed {
            Some(typed) => typed,
            None => hand.level,
        };
        let by = |fine: bool| if fine { FINE } else { STEP };
        match key {
            // Louder than it can be set here: it stays as it is. Only a mute ends.
            LevelKey::Step { up: true, .. }
                if hand.typed.is_none() && from >= MOST && !self.is_quiet(hand.id) => {}
            LevelKey::Step { up: true, fine } => {
                let to = louder(from, by(fine));
                if hand.typed.is_none() && to > self.limit(hand.id) {
                    turn.say(Word::Why(Why::Ahead));
                } else if hand.typed == Some(to) && self.is_leap() {
                    // 100% waits already.
                    turn.say(Word::Why(Why::AtMost));
                } else {
                    self.move_to(to, turn);
                }
            }
            LevelKey::Step { up: false, fine } => self.move_to(quieter(from, by(fine)), turn),
            LevelKey::Least => self.move_to(0, turn),
            LevelKey::Most => self.move_to(MOST, turn),
            LevelKey::Digit(digit) => {
                let typed = Some(typed(hand.typed, digit));
                self.hand = Some(Hand { typed, ..hand });
            }
            LevelKey::Back => {
                let typed = shorter(hand.typed);
                self.hand = Some(Hand { typed, ..hand });
            }
        }
    }

    /// Does the pointer hold the level?
    pub fn is_pulled(&self) -> bool {
        match &self.hand {
            Some(hand) => hand.beside.is_some(),
            None => false,
        }
    }

    /// The pointer takes hold of the fan, if there is something to hold there: see
    /// [`Model::is_pulled`].
    pub fn grab(&mut self, now: Now, touch: Option<Touch>) -> Turn {
        let mut turn = self.pass(now);
        let (Some(hand), Some(touch)) = (self.hand, touch) else {
            return turn;
        };
        // It waits since the pointer has let go of the first click.
        let clicked = hand.beside.is_none() && hand.by == By::Click;
        self.ends_hold();
        let hand = self.hand.unwrap_or(hand);
        if touch.off > NEAR {
            return turn;
        }
        if self.stops(hand.id, &mut turn) {
            return turn;
        }
        if !self.whole {
            turn.say(Word::Why(Why::OnlySteps));
            return turn;
        }
        if self.is_hushed(hand.id) {
            turn.say(Word::Why(Why::MutedJustNow));
            return turn;
        }
        self.begin_hold(hand.id);
        // The second click on what waits for one. It sets that when it lets go.
        if let (true, Some(typed)) = (clicked, hand.typed) {
            let gap = (touch.level as i64).saturating_sub(typed as i64);
            if gap < BESIDE && gap > BESIDE.saturating_neg() {
                self.hand = Some(Hand {
                    beside: Some(gap),
                    press: Some(touch.level),
                    by: By::Again,
                    ..hand
                });
                return turn;
            }
        }
        // Above 100% the last wave is the bright one.
        let gap = (touch.level as i64).saturating_sub(settable(hand.level) as i64);
        // The first wave and the last one are always meant as such.
        let ends = touch.level == 0 || touch.level >= MOST;
        let keeps = gap == 0 || !ends && gap < BESIDE && gap > BESIDE.saturating_neg();
        self.hand = Some(Hand {
            beside: Some(if keeps { gap } else { 0 }),
            press: Some(touch.level),
            by: By::Click,
            typed: None,
            ..hand
        });
        if !keeps {
            self.move_to(touch.level, &mut turn);
        }
        turn
    }

    /// The pointer moves, and holds the level.
    pub fn drag(&mut self, now: Now, touch: Option<Touch>) -> Turn {
        let mut turn = self.pass(now);
        let Some(hand) = self.hand else {
            return turn;
        };
        let Some(beside) = hand.beside else {
            return turn;
        };
        let (level, press) = match touch {
            Some(touch) if touch.off <= AWAY => {
                let level = level_beside(touch.level, beside);
                // A hand that clicks trembles a little.
                let trembles = match hand.press {
                    Some(at) => (at.abs_diff(touch.level) as i64) < BESIDE,
                    None => false,
                };
                (level, if trembles { hand.press } else { None })
            }
            _ => (hand.was, None),
        };
        let held = hand.typed.unwrap_or(settable(hand.level));
        // Back from where it waited: nothing was heard, and nothing changes.
        let back = hand.typed.is_some() && settable(level) == settable(hand.level);
        let moves = settable(level) != held && !back;
        if moves {
            // What is refused has pulled nothing: a click is still one.
            if let Some(why) = self.why_not(Wish::Level, hand.id) {
                turn.say(Word::Why(why));
                return turn;
            }
        }
        // What a key has made is the pointer's only once that has changed it. A click that is
        // pulled is none any more.
        let by = match hand.by {
            By::Key if !moves && !back => By::Key,
            _ if press.is_none() => By::Pull,
            By::Again => By::Again,
            _ => By::Click,
        };
        self.hand = Some(Hand {
            press,
            by,
            typed: if back { None } else { hand.typed },
            ..hand
        });
        if moves {
            self.move_to(level, &mut turn);
        }
        turn
    }

    /// What letting go now would set the level for. `None` if it sets nothing: a key has made what
    /// waits, or it comes from a first click.
    fn cause_of_letting_go(&self) -> Option<Cause> {
        let hand = self.hand.filter(|it| it.beside.is_some())?;
        match (hand.typed, hand.by) {
            (Some(_), By::Pull) => Some(Cause::Pulled),
            (Some(_), By::Again) => Some(Cause::Twice),
            (Some(_), By::Key) => None,
            (Some(typed), By::Click) => {
                let may = self.may_want(hand.id, typed, Cause::Move);
                may.then_some(Cause::Move)
            }
            // Nothing waits: that was asked for while it was moved.
            (None, _) => Some(Cause::Move),
        }
    }

    /// The pointer does not hold the level any more, and nothing is set. What waits goes on
    /// waiting: after a click for a second one or for Enter, else for Enter.
    pub fn ends_hold(&mut self) {
        let Some(hand) = self.hand.filter(|it| it.beside.is_some()) else {
            return;
        };
        let clicks = matches!(hand.by, By::Click | By::Again) && self.is_leap();
        self.hand = Some(Hand {
            beside: None,
            press: None,
            by: if clicks { By::Click } else { By::Key },
            ..hand
        });
    }

    /// The pointer lets go. What it has pulled is kept. But what a key has made of it waits
    /// for Enter, and a click that would be a jump for a second one, or for Enter.
    pub fn lets_go(&mut self, now: Now) -> Turn {
        let mut turn = self.pass(now);
        match self.cause_of_letting_go() {
            Some(cause) => self.let_go(cause, &mut turn),
            None => self.ends_hold(),
        }
        turn
    }

    /// Enter or Tab: the hand is empty, and what it did is kept.
    pub fn keep(&mut self, now: Now) -> Turn {
        let mut turn = self.pass(now);
        self.let_go(Cause::Enter, &mut turn);
        turn
    }

    fn let_go(&mut self, cause: Cause, turn: &mut Turn) {
        let Some(hand) = self.hand.take() else {
            return;
        };
        let level = match hand.typed {
            Some(typed) => typed,
            None => hand.level,
        };
        if !hand.moved && (hand.typed.is_none() || level == hand.was) {
            return;
        }
        self.went = None;
        let muted = self.ends_mute(hand.id);
        let waits = self.wait(hand.id).is_some();
        if !waits && muted.is_none() && self.told_level(hand.id) == Some(level) {
            // It holds already.
            if level != hand.was || hand.was_muted == Some(true) {
                let again = hand.was_muted == Some(true);
                self.say_level(hand.id, again, turn);
            }
            return;
        }
        let mut same = false;
        if let Some(wait) = self.wait(hand.id) {
            same = wait.level == level && (muted.is_none() || wait.muted == muted);
        }
        // It was done, and somebody else has changed it since. It waits to be asked for anew.
        if hand.typed.is_some() && self.lowered(hand.id).is_some() {
            same = false;
        }
        if same {
            // It is on its way.
            if let Some(wait) = self.wait(hand.id) {
                let tells = Wait {
                    tells: true,
                    meant: wait.meant || cause != Cause::Move,
                    ..*wait
                };
                self.put_wait(hand.id, Some(tells));
            }
            return;
        }
        match self.what_stops(hand.id) {
            // The hand is empty by now. Whoever pressed Enter has to hear that.
            Some(why) => turn.say(Word::LevelDropped(level, why)),
            None => self.want_level(hand.id, level, muted, true, cause, turn),
        }
    }

    /// The hand is empty, and what was there before comes back.
    pub fn give_back(&mut self, now: Now) -> Turn {
        let mut turn = self.pass(now);
        self.bring_back(&mut turn);
        turn
    }

    /// The same, on the way to something else.
    pub(crate) fn bring_back(&mut self, turn: &mut Turn) {
        let Some(hand) = self.hand.take() else {
            return;
        };
        if !hand.moved || self.is_deaf() {
            return;
        }
        let mut muted = None;
        // What was above 100% can only come back to that.
        let told = self.told_level(hand.id);
        let mut holds = told == Some(hand.was) || told == Some(settable(hand.was));
        if self.kind(hand.id) != Some(Kind::Microphone) {
            muted = hand.was_muted;
            holds = holds && self.muted(hand.id) == muted;
        }
        if self.wait(hand.id).is_none() && holds {
            return;
        }
        self.want_level(hand.id, hand.was, muted, false, Cause::Before, turn);
    }

    /// The hand is empty: nothing can be done with what it held.
    pub(crate) fn drop_hand(&mut self, id: ThingId) {
        if let Some(hand) = self.hand {
            if hand.id == id {
                self.hand = None;
            }
        }
    }

    /// Louder or quieter by a step, by a key that works from anywhere.
    pub(crate) fn nudge(&mut self, up: bool, turn: &mut Turn) {
        let Some(id) = self.chosen else {
            return;
        };
        if self.is_hushed(id) {
            turn.say(Word::Why(Why::MutedJustNow));
            return;
        }
        if let Some(hand) = &self.hand {
            if hand.id == id {
                self.press(LevelKey::Step { up, fine: false }, turn);
                return;
            }
        }
        let level = match (self.lowered(id), self.level(id)) {
            (Some(level), _) | (None, Some(level)) => level,
            (None, None) => return,
        };
        let to = if up {
            louder(level, STEP)
        } else {
            quieter(level, STEP)
        };
        self.went = None;
        let muted = self.ends_mute(id);
        self.want_level(id, to, muted, true, Cause::Move, turn);
    }

    /// It was muted just now, not by this panel. The first key that would let it sound
    /// again does nothing.
    pub(crate) fn is_hushed(&mut self, id: ThingId) -> bool {
        let Some(hush) = self.hush else {
            return false;
        };
        if hush.id != id {
            return false;
        }
        self.hush = None;
        self.now.ms < hush.until && self.is_quiet(id)
    }

    /// Mutes or not, whichever it is not.
    pub(crate) fn turn_mute(&mut self, turn: &mut Turn) {
        let Some(id) = self.chosen else {
            return;
        };
        let Some(muted) = self.muted(id) else {
            return;
        };
        if muted && self.is_hushed(id) {
            turn.say(Word::Why(Why::MutedJustNow));
            return;
        }
        // A level that is on its way, or waits for that, must not undo it.
        if let Some(wait) = self.wait(id) {
            let new = Wait {
                muted: if wait.again { Some(!muted) } else { None },
                mutes: Mutes::Within,
                ..*wait
            };
            self.put_wait(id, Some(new));
        }
        // It goes before what the hand would bring back.
        if let Some(hand) = self.hand {
            if hand.id == id {
                self.hand = Some(Hand {
                    was_muted: Some(!muted),
                    ..hand
                });
            }
        }
        self.begin(id, Doing::Muting(id, !muted), Want::Mute(!muted), turn);
    }
}
