//! The connection to one daemon as a state machine: which requests wait, which are out,
//! which subscriptions hold, and when to try again. It reads no clock, opens no socket
//! and knows no encoding. Times are milliseconds that only go up.
//!
//! What it promises, and `tests` tries with random play:
//!
//! * A request that was taken ends once: answered, failed, or let go by its caller. At
//!   its deadline at the latest.
//! * An answer counts only for a request that is out on this connection.
//! * Between two attempts to connect there is a pause, and it grows.
//! * Every subscription is asked for anew on every connection.
//! * A daemon of another build is not tried again, whoever asks for it, until there is
//!   another one.
//! * Nothing in here grows with what the daemon sends.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::Limits;
use crate::error::{NotSent, Unknown, Why};

/// A request, by a number that is never used again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CallId(pub u64);

/// A subscription of a caller. It outlives the connections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubId(pub u64);

/// A request of the machine's own: a subscription or the end of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ControlId(pub u64);

/// Whether there is a daemon to talk to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Presence {
    /// The first attempt has not ended. It takes a moment only.
    Connecting,
    /// It took the connection.
    Here,
    /// It is not there. The client keeps trying.
    Away(Why),
}

/// What is to be written next.
#[derive(Debug, PartialEq, Eq)]
pub enum Request<S, N> {
    Call(CallId),
    Subscribe(ControlId, S),
    /// The name of the subscription that ends.
    Cancel(ControlId, N),
}

/// What somebody has to be told.
#[derive(Debug, PartialEq, Eq)]
pub enum Word {
    NotSent(CallId, NotSent),
    Unknown(CallId, Unknown),
    /// Also concerns every subscription.
    Presence(Presence),
}

#[derive(Debug)]
enum Link {
    /// Try again at this time.
    Down {
        until: u64,
    },
    Connecting {
        since: u64,
    },
    Up {
        since: u64,
    },
    /// It speaks another version. The connection is kept, because its end is how we
    /// learn that another daemon has come. That costs nothing, and trying again would.
    Foreign {
        since: u64,
    },
    /// For good.
    Stopped,
}

#[derive(Debug)]
struct Call {
    deadline: u64,
    bytes: usize,
}

#[derive(Debug)]
struct Sub<S, N> {
    /// What is asked for.
    wanted: S,
    stage: Stage<N>,
    /// Before it is asked for again after a refusal.
    pause: u64,
}

#[derive(Debug)]
enum Stage<N> {
    Off,
    Asked,
    /// The name it has on this connection.
    On(N),
    Refused {
        until: u64,
    },
    /// Its reader has missed something and did not read that yet.
    Held,
}

#[derive(Debug)]
struct Control {
    asked: u64,
    /// `None` if it ends a subscription, or if the caller has gone meanwhile.
    sub: Option<SubId>,
}

/// `S` is what a subscription asks for, and `N` the name it gets on a connection. In lines
/// of JSON they are the streams and a text of the daemon's.
#[derive(Debug)]
pub struct Machine<S = Vec<String>, N = String> {
    limits: Limits,
    link: Link,
    presence: Presence,
    /// Before the next attempt but one.
    pause: u64,
    attempt: u64,
    /// Everybody who still waits for an answer.
    calls: BTreeMap<CallId, Call>,
    /// Those of them that were not written yet.
    waiting: VecDeque<CallId>,
    waiting_bytes: usize,
    /// What the daemon has and did not answer, also when nobody waits any more: it
    /// counts them too.
    out: BTreeSet<CallId>,
    subs: BTreeMap<SubId, Sub<S, N>>,
    controls: BTreeMap<ControlId, Control>,
    /// Subscriptions that the daemon still holds and nobody wants.
    cancels: Vec<N>,
    next_control: u64,
}

/// Controls that are out at the same time.
const CONTROLS: usize = 8;
/// Between two attempts that somebody asked for.
const HASTE: u64 = 250;
/// As a time: not by itself.
const NEVER: u64 = u64::MAX;
const FIRST_REFUSAL: u64 = 1_000;
const LONGEST_REFUSAL: u64 = 60_000;

impl<S: Clone, N> Machine<S, N> {
    pub fn new(limits: Limits) -> Self {
        Self {
            pause: limits.first_pause,
            limits,
            link: Link::Down { until: 0 },
            presence: Presence::Connecting,
            attempt: 0,
            calls: BTreeMap::new(),
            waiting: VecDeque::new(),
            waiting_bytes: 0,
            out: BTreeSet::new(),
            subs: BTreeMap::new(),
            controls: BTreeMap::new(),
            cancels: Vec::new(),
            next_control: 0,
        }
    }

    pub const fn presence(&self) -> &Presence {
        &self.presence
    }

    // What callers want.

    /// Takes a request, or says at once why not. While the first attempt is under way it
    /// waits; without a daemon it does not.
    pub fn call(&mut self, id: CallId, bytes: usize, deadline: u64) -> Result<(), NotSent> {
        if matches!(self.link, Link::Stopped) {
            return Err(NotSent::Stopped);
        }
        if let Presence::Away(why) = &self.presence
            && !matches!(self.link, Link::Connecting { .. })
        {
            return Err(NotSent::Away(why.clone()));
        }
        if self.waiting.len() >= self.limits.waiting
            || (!self.waiting.is_empty() && self.waiting_bytes + bytes > self.limits.waiting_bytes)
        {
            return Err(NotSent::Busy);
        }
        self.calls.insert(id, Call { deadline, bytes });
        self.waiting.push_back(id);
        self.waiting_bytes += bytes;
        Ok(())
    }

    /// Its caller has gone. What was not sent is not sent any more.
    pub fn let_go(&mut self, id: CallId) {
        if let Some(call) = self.calls.remove(&id)
            && !self.out.contains(&id)
        {
            self.unqueue(id, &call);
        }
    }

    fn unqueue(&mut self, id: CallId, call: &Call) {
        self.waiting.retain(|it| *it != id);
        self.waiting_bytes -= call.bytes;
    }

    pub fn subscribe(&mut self, id: SubId, wanted: S) {
        let sub = Sub {
            wanted,
            stage: Stage::Off,
            pause: FIRST_REFUSAL,
        };
        self.subs.insert(id, sub);
    }

    pub fn unsubscribe(&mut self, id: SubId) {
        match self.subs.remove(&id).map(|sub| sub.stage) {
            Some(Stage::On(name)) => self.cancels.push(name),
            // Cancelled once the daemon has given it a name.
            Some(Stage::Asked) => {
                for control in self.controls.values_mut() {
                    if control.sub == Some(id) {
                        control.sub = None;
                    }
                }
            }
            _ => {}
        }
    }

    /// Somebody has reason to believe that the daemon is there now. One of another build is
    /// there, and trying it again does not change it.
    pub fn hurry(&mut self, now: u64) {
        if let Link::Down { until } = self.link
            && until != NEVER
        {
            self.another(now);
        }
    }

    /// The daemon that was there is not there any more, or another one is.
    pub fn another(&mut self, now: u64) {
        if let Link::Down { until } = &mut self.link {
            *until = (*until).min(now.max(self.attempt.saturating_add(HASTE)));
        }
    }

    // What happens on the connection.

    /// Whether to connect now.
    pub fn connects(&mut self, now: u64) -> bool {
        let due = matches!(self.link, Link::Down { until } if until <= now && until != NEVER);
        if due {
            self.link = Link::Connecting { since: now };
            self.attempt = now;
        }
        due
    }

    pub fn connected(&mut self, now: u64, words: &mut Vec<Word>) {
        self.link = Link::Up { since: now };
        self.is(Presence::Here, words);
    }

    /// The attempt failed or the connection ended.
    pub fn lost(&mut self, now: u64, why: Why, words: &mut Vec<Word>) {
        // A connection that ends at once is no better than none. Only one that held for
        // a while starts the pauses from the beginning.
        if let Link::Up { since } | Link::Foreign { since } = self.link
            && now.saturating_sub(since) >= self.limits.steady
        {
            self.pause = self.limits.first_pause;
        }
        // The same daemon gives the same answer, and another one is heard of.
        let until = match why {
            Why::Mismatch(_) => NEVER,
            _ => now.saturating_add(self.pause),
        };
        self.link = Link::Down { until };
        self.pause = self
            .pause
            .saturating_mul(2)
            .min(self.limits.longest_pause)
            .max(1);
        self.fail_all(&why, words);
        self.is(Presence::Away(why), words);
    }

    /// The daemon has shown that it speaks something else.
    pub fn foreign(&mut self, now: u64, why: Why, words: &mut Vec<Word>) {
        self.link = Link::Foreign { since: now };
        self.fail_all(&why, words);
        self.is(Presence::Away(why), words);
    }

    /// For good: nobody drives the connection any more.
    pub fn stop(&mut self) -> Vec<Word> {
        self.link = Link::Stopped;
        self.waiting.clear();
        let calls = std::mem::take(&mut self.calls).into_keys();
        let words = calls.map(|id| match self.out.contains(&id) {
            true => Word::Unknown(id, Unknown::Stopped),
            false => Word::NotSent(id, NotSent::Stopped),
        });
        words.collect()
    }

    fn fail_all(&mut self, why: &Why, words: &mut Vec<Word>) {
        for id in std::mem::take(&mut self.calls).into_keys() {
            words.push(if self.out.contains(&id) {
                Word::Unknown(id, Unknown::Lost(why.clone()))
            } else {
                Word::NotSent(id, NotSent::Away(why.clone()))
            });
        }
        self.waiting.clear();
        self.waiting_bytes = 0;
        self.out.clear();
        self.controls.clear();
        self.cancels.clear();
        for sub in self.subs.values_mut() {
            sub.stage = Stage::Off;
            sub.pause = FIRST_REFUSAL;
        }
    }

    fn is(&mut self, presence: Presence, words: &mut Vec<Word>) {
        if self.presence != presence {
            self.presence = presence.clone();
            words.push(Word::Presence(presence));
        }
    }

    /// What to write next. From here on nobody can say that it was not done.
    pub fn next_request(&mut self, now: u64) -> Option<Request<S, N>> {
        if !matches!(self.link, Link::Up { .. }) {
            return None;
        }
        if self.controls.len() < CONTROLS {
            // Subscriptions go before requests: what is read afterwards is newer.
            let mut subs = self.subs.iter_mut();
            let wanted = subs.find(|(_, sub)| matches!(sub.stage, Stage::Off));
            if let Some((id, sub)) = wanted {
                sub.stage = Stage::Asked;
                let (id, wanted) = (*id, sub.wanted.clone());
                return Some(Request::Subscribe(self.control(now, Some(id)), wanted));
            }
            if let Some(name) = self.cancels.pop() {
                return Some(Request::Cancel(self.control(now, None), name));
            }
        }
        if self.out.len() < self.limits.in_flight
            && let Some(id) = self.waiting.pop_front()
        {
            self.waiting_bytes -= self.calls.get(&id).map_or(0, |it| it.bytes);
            self.out.insert(id);
            return Some(Request::Call(id));
        }
        None
    }

    fn control(&mut self, asked: u64, sub: Option<SubId>) -> ControlId {
        self.next_control += 1;
        let id = ControlId(self.next_control);
        self.controls.insert(id, Control { asked, sub });
        id
    }

    /// An answer has come. Whether somebody waits for it.
    pub fn answered(&mut self, id: CallId) -> bool {
        self.out.remove(&id) && self.calls.remove(&id).is_some()
    }

    /// The daemon has given a subscription a name. Whose it is, if anybody still wants it.
    pub fn accepted(&mut self, id: ControlId, name: N) -> Option<SubId> {
        let Some(sub) = self.controls.remove(&id)?.sub else {
            self.cancels.push(name);
            return None;
        };
        let held = self.subs.get_mut(&sub)?;
        held.stage = Stage::On(name);
        held.pause = FIRST_REFUSAL;
        Some(sub)
    }

    /// The daemon did not give what was asked. It is asked again after a while: the
    /// reason may be that it is busy.
    pub fn refused(&mut self, now: u64, id: ControlId) -> Option<SubId> {
        let sub = self.controls.remove(&id)?.sub?;
        self.subs.get_mut(&sub)?.refuse(now);
        Some(sub)
    }

    // For a daemon whose subscriptions have an end of their own. `control` is there as long
    // as the daemon has not accepted the subscription.

    /// The daemon has ended it. It is asked for again after a while.
    pub fn ended(&mut self, now: u64, id: SubId, control: Option<ControlId>) {
        self.forget(control);
        if let Some(sub) = self.subs.get_mut(&id) {
            sub.refuse(now);
        }
    }

    /// The daemon has ended it, and there will never be more.
    pub fn finished(&mut self, id: SubId, control: Option<ControlId>) {
        self.forget(control);
        self.subs.remove(&id);
    }

    /// What comes for it is of no use. It is cancelled and asked for again after a while.
    pub fn cut(&mut self, now: u64, id: SubId, control: Option<ControlId>, name: N) {
        if let Some(sub) = self.cancel(id, control, name) {
            sub.refuse(now);
        }
    }

    /// Its reader is too slow. It is cancelled, and asked for again after [`Self::read_on`].
    pub fn hold(&mut self, id: SubId, control: Option<ControlId>, name: N) {
        if let Some(sub) = self.cancel(id, control, name) {
            sub.stage = Stage::Held;
        }
    }

    /// Whether it was held.
    pub fn read_on(&mut self, id: SubId) -> bool {
        let sub = self.subs.get_mut(&id);
        let held = sub.filter(|sub| matches!(sub.stage, Stage::Held));
        held.map(|sub| sub.stage = Stage::Off).is_some()
    }

    fn forget(&mut self, control: Option<ControlId>) {
        if let Some(control) = control {
            self.controls.remove(&control);
        }
    }

    fn cancel(&mut self, id: SubId, control: Option<ControlId>, name: N) -> Option<&mut Sub<S, N>> {
        self.forget(control);
        let sub = self.subs.get_mut(&id);
        // Whoever gave it up after it was accepted has done this already.
        if sub.is_some() || control.is_some() {
            self.cancels.push(name);
        }
        sub
    }

    // Time.

    /// Does what time does: afterwards [`Self::next_wake`] is in the future, once
    /// [`Self::gives_up`] and [`Self::connects`] have been asked too.
    pub fn tick(&mut self, now: u64, words: &mut Vec<Word>) {
        for sub in self.subs.values_mut() {
            if matches!(sub.stage, Stage::Refused { until } if until <= now) {
                sub.stage = Stage::Off;
            }
        }
        let late = |(id, call): (&CallId, &Call)| (call.deadline <= now).then_some(*id);
        let late: Vec<_> = self.calls.iter().filter_map(late).collect();
        for id in late {
            if self.out.contains(&id) {
                self.calls.remove(&id);
                words.push(Word::Unknown(id, Unknown::TimedOut));
            } else {
                self.let_go(id);
                words.push(Word::NotSent(id, NotSent::TimedOut));
            }
        }
    }

    /// Whether the daemon has left a subscription, or the attempt to connect, without an
    /// answer for so long that this connection is given up. Requests of callers have
    /// their own deadlines, and a slow answer to one says nothing about the others.
    pub fn gives_up(&self, now: u64) -> bool {
        self.patience().is_some_and(|end| end <= now)
    }

    fn patience(&self) -> Option<u64> {
        let since = match self.link {
            Link::Connecting { since } => Some(since),
            _ => self.controls.values().map(|it| it.asked).min(),
        };
        since.map(|it| it.saturating_add(self.limits.patience))
    }

    /// When time alone changes something. `None` means that it never does.
    pub fn next_wake(&self) -> Option<u64> {
        let deadlines = self.calls.values().map(|it| it.deadline);
        let link = match self.link {
            Link::Down { until } => Some(until).filter(|it| *it != NEVER),
            _ => None,
        };
        let refused = self.subs.values().filter_map(|it| match it.stage {
            Stage::Refused { until } => Some(until),
            _ => None,
        });
        let wakes = deadlines.chain(link).chain(self.patience()).chain(refused);
        wakes.min()
    }
}

impl<S, N> Sub<S, N> {
    fn refuse(&mut self, now: u64) {
        self.stage = Stage::Refused {
            until: now.saturating_add(self.pause),
        };
        self.pause = self.pause.saturating_mul(2).min(LONGEST_REFUSAL);
    }
}

impl Machine {
    /// Who gets an event. One that does not say for which subscription it is goes to all
    /// that have its stream.
    pub fn event(&self, name: Option<&str>, stream: &str) -> Vec<SubId> {
        let gets = |sub: &Sub<Vec<String>, String>| match (&sub.stage, name) {
            (Stage::On(own), Some(name)) => own == name,
            (Stage::On(_), None) => sub.wanted.iter().any(|it| it == stream),
            _ => false,
        };
        let subs = self.subs.iter().filter(|(_, sub)| gets(sub));
        subs.map(|(id, _)| *id).collect()
    }
}

#[cfg(test)]
mod tests;
