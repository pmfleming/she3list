//! The record: what was told, what is under way, and what the owner has open.

use crate::draft::Draft;
use crate::past::Range;
use crate::seam::{
    Ask, Battery, Idle, Levels, Limits, Mode, Modes, Now, Pack, PackId, Period, Point, Reserve,
    Rest, Sleep, Want,
};
use crate::used::Sums;

/// So long an answer is waited for.
pub const ANSWER_MS: u64 = 10_000;
/// The same when a battery has to take something.
pub const WORK_MS: u64 = 60_000;
/// So long after the answer a message has to show that it was done.
pub const SHOW_MS: u64 = 5_000;
/// When the daemon goes away, what it told last is shown for so long: most of the time it is
/// only started again.
pub const GONE_MS: u64 = 1_000;
/// Energy that was added up is good for so long.
pub const USED_MS: u64 = 60_000;
/// So long after a request for the history that came to nothing it is asked for again.
pub const PAST_MS: u64 = 60_000;
/// So many packs of a battery are shown. Laptops have no more, and there is no room for a
/// third one; of any others the panel says how many there are.
pub const PACKS: usize = 2;

/// How the daemon stands.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Service {
    /// Nothing was told yet.
    New,
    /// It answers.
    Well,
    /// It does not.
    Down,
}

/// A row of the list.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Row {
    /// The battery.
    Battery,
    /// A power mode.
    Mode(Mode),
    /// Locking or sleeping.
    Rest(Rest),
}

/// A tab of the page.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Page {
    /// History, power mode or sleep: what the row is about.
    First,
    /// The levels.
    Levels,
    /// The energy by application.
    Used,
    /// What is left of the battery.
    Health,
}

/// Things of one kind are asked for one after the other.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
#[expect(missing_docs, reason = "the names say it")]
pub enum Kind {
    Read,
    Past,
    Used,
    Battery,
    Mode,
    Tune,
    Levels,
    Reserve,
    Idle,
    Rest,
    Awake,
    Spare,
}

/// The kind of a request.
pub fn kind(want: &Want) -> Kind {
    match want {
        Want::Read => Kind::Read,
        Want::Past => Kind::Past,
        Want::Used(_) => Kind::Used,
        Want::Protect(..)
        | Want::Limits(..)
        | Want::Once(_)
        | Want::Pause(..)
        | Want::Calibrate(..) => Kind::Battery,
        Want::Mode(_) | Want::Follow => Kind::Mode,
        Want::Tune(..) => Kind::Tune,
        Want::Levels(_) => Kind::Levels,
        Want::Reserve(_) => Kind::Reserve,
        Want::Idle(_) => Kind::Idle,
        Want::Rest(_) => Kind::Rest,
        Want::Awake(_) => Kind::Awake,
        Want::Spare => Kind::Spare,
    }
}

/// Something that was asked for and is not done yet.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Errand {
    /// The request.
    pub ask: Ask,
    /// It was answered, and a message has to show it, or that the daemon is not at it any
    /// more.
    pub said: bool,
    /// The wait ends here. `None` while the daemon says that it is at it.
    pub until: Option<u64>,
}

/// Something that did not work.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Trouble {
    /// What was wanted.
    pub want: Want,
    /// No answer came, so perhaps it was done after all.
    pub unknown: bool,
}

/// A countdown to hibernating.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Count {
    /// It ends here.
    pub end: u64,
    /// So many seconds it began with.
    pub all: u32,
}

/// Everything the panel knows.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Model {
    /// The time of the last call.
    pub now: Now,
    /// The daemon.
    pub service: Service,
    /// It went away a moment ago. When this comes and it is not back, it does not answer.
    pub gone: Option<u64>,
    /// The battery, if there is one.
    pub battery: Option<Battery>,
    /// So many of its packs are only counted, see [`PACKS`].
    pub unshown: usize,
    /// The power modes, if they are known.
    pub modes: Option<Modes>,
    /// Sleeping. `None` before anything was told.
    pub sleep: Option<Sleep>,
    /// The idle times, if they are known.
    pub idle: Option<Idle>,
    /// Somebody acts on them.
    pub acts: bool,
    /// Somebody looks at the panel.
    pub open: bool,
    /// The chosen row.
    pub row: Row,
    /// The open tab of its page.
    pub page: Page,
    /// The pack that limits are about.
    pub pack: PackId,
    /// What is under way, at most one of a kind.
    pub errands: Vec<Errand>,
    /// What did not work last.
    pub trouble: Option<Trouble>,
    /// The points of the last seven days, once they were told.
    pub past: Option<Vec<Point>>,
    /// The time of the last point when they were asked for.
    pub past_of: Option<i64>,
    /// The last request for them came to nothing, at this time. Another one is not sent at
    /// once, see [`Model::past_at`].
    pub past_failed: Option<u64>,
    /// How much of the history is shown.
    pub range: Range,
    /// Since when energy is added up.
    pub period: Period,
    /// The energy, and of which period.
    pub used: Option<(Period, Sums)>,
    /// When it was told. `None` if it has to be read again before it counts as known.
    pub used_at: Option<u64>,
    /// What the owner has in the hand.
    pub draft: Option<Draft>,
    /// The countdown.
    pub count: Option<Count>,
    /// It has ended, and no message says what became of it.
    pub ended: bool,
    /// The number of the last request.
    pub last: u32,
}

impl Model {
    /// A record that has heard nothing yet.
    pub fn new(range: Range, period: Period) -> Model {
        Model {
            now: Now {
                ms: 0,
                utc: 0,
                offset: 0,
            },
            service: Service::New,
            gone: None,
            battery: None,
            unshown: 0,
            modes: None,
            sleep: None,
            idle: None,
            acts: false,
            open: false,
            row: Row::Battery,
            page: Page::First,
            pack: PackId(0),
            errands: Vec::new(),
            trouble: None,
            past: None,
            past_of: None,
            past_failed: None,
            range,
            period,
            used: None,
            used_at: None,
            draft: None,
            count: None,
            ended: false,
            last: 0,
        }
    }

    /// Does the daemon not answer?
    pub fn is_down(&self) -> bool {
        self.service == Service::Down
    }

    /// The pack that limits are about.
    pub fn this(&self) -> Option<&Pack> {
        self.pack_of(self.pack)
    }

    /// The pack with this number.
    pub fn pack_of(&self, id: PackId) -> Option<&Pack> {
        let Some(battery) = &self.battery else {
            return None;
        };
        let mut i = 0;
        while i < battery.packs.len() {
            if let Some(pack) = battery.packs.get(i) {
                if pack.id == id {
                    return Some(pack);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Are there several packs?
    pub fn has_several(&self) -> bool {
        match &self.battery {
            Some(battery) => battery.packs.len() > 1,
            None => false,
        }
    }

    /// What is under way of this kind.
    pub fn errand(&self, of: Kind) -> Option<Errand> {
        let mut i = 0;
        while i < self.errands.len() {
            if let Some(errand) = self.errands.get(i) {
                if kind(&errand.ask.want) == of {
                    return Some(*errand);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Is something of this kind under way?
    pub fn is_busy(&self, of: Kind) -> bool {
        self.errand(of).is_some()
    }

    /// Something of this kind has failed.
    pub fn failed(&self, of: Kind) -> Option<Trouble> {
        match self.trouble {
            Some(trouble) if kind(&trouble.want) == of => Some(trouble),
            _ => None,
        }
    }

    /// The limits of the shown pack as they were asked for. [`Limits::holds`] says what the
    /// battery keeps to as long as it has not taken them.
    pub fn limits(&self) -> Option<Limits> {
        self.limits_of(self.pack)
    }

    /// The same of any pack.
    pub fn limits_of(&self, id: PackId) -> Option<Limits> {
        let Some(pack) = self.pack_of(id) else {
            return None;
        };
        let Some(told) = pack.limits else {
            return None;
        };
        let mut wanted = None;
        if let Some(trouble) = self.failed(Kind::Battery) {
            wanted = Some(trouble.want);
        }
        if let Some(errand) = self.errand(Kind::Battery) {
            wanted = Some(errand.ask.want);
        }
        if let Some(Want::Limits(id, resume, stop)) = wanted {
            if id == pack.id {
                let holds = match told.holds {
                    _ if !told.on => None,
                    Some(holds) => Some(holds),
                    None if told.resume == resume && told.stop == stop => None,
                    None => Some((told.resume, told.stop)),
                };
                return Some(Limits {
                    on: told.on,
                    resume,
                    stop,
                    holds,
                });
            }
        }
        Some(told)
    }

    /// What the battery keeps to now: resume and stop.
    pub fn keeps(&self) -> Option<(u32, u32)> {
        self.keeps_of(self.pack)
    }

    /// The same of any pack.
    pub fn keeps_of(&self, id: PackId) -> Option<(u32, u32)> {
        match self.limits_of(id) {
            Some(limits) => match limits.holds {
                Some(holds) => Some(holds),
                None => Some((limits.resume, limits.stop)),
            },
            None => None,
        }
    }

    /// Are the limits of the shown pack on?
    pub fn is_protected(&self) -> bool {
        match self.limits() {
            Some(limits) => limits.on,
            None => false,
        }
    }

    /// The levels as they were set last. Without a battery there are none.
    pub fn levels(&self) -> Option<Levels> {
        let Some(battery) = &self.battery else {
            return None;
        };
        if let Some(errand) = self.errand(Kind::Levels) {
            if let Want::Levels(levels) = errand.ask.want {
                return Some(levels);
            }
        }
        Some(battery.levels)
    }

    /// Hibernating by itself, as it was set last. If the daemon tells nothing that can be, it
    /// is not known, whatever was asked for.
    pub fn reserve(&self) -> Option<Reserve> {
        let told = match &self.sleep {
            Some(sleep) => sleep.reserve,
            None => None,
        };
        if told.is_none() {
            return None;
        }
        if let Some(errand) = self.errand(Kind::Reserve) {
            if let Want::Reserve(reserve) = errand.ask.want {
                return Some(reserve);
            }
        }
        told
    }

    /// Does the computer sleep by itself, and do its lid and its idle times count?
    pub fn dozes(&self) -> bool {
        self.acts && self.idle.is_some()
    }

    /// The idle times as they were set last.
    pub fn times(&self) -> Option<Idle> {
        if self.idle.is_none() {
            return None;
        }
        if let Some(errand) = self.errand(Kind::Idle) {
            if let Want::Idle(idle) = errand.ask.want {
                return Some(idle);
            }
        }
        self.idle
    }

    /// Asks for something. The kind must be free.
    pub(crate) fn ask(&mut self, want: Want) -> Ask {
        self.last = self.last.saturating_add(1);
        let ask = Ask {
            number: self.last,
            want,
        };
        let wait = match kind(&want) {
            Kind::Battery => WORK_MS,
            _ => ANSWER_MS,
        };
        self.errands.push(Errand {
            ask,
            said: false,
            until: Some(self.now.ms.saturating_add(wait)),
        });
        ask
    }

    /// Takes what is under way at this place out of the list.
    pub(crate) fn take_errand(&mut self, place: usize) -> Option<Errand> {
        let mut out = None;
        let mut left: Vec<Errand> = Vec::new();
        let mut i = 0;
        while i < self.errands.len() {
            if let Some(errand) = self.errands.get(i) {
                if i == place {
                    out = Some(*errand);
                } else {
                    left.push(*errand);
                }
            }
            i = i.saturating_add(1);
        }
        self.errands = left;
        out
    }

    /// Seconds until the computer hibernates, at least one, while that is counted.
    pub fn counts(&self) -> Option<u32> {
        let Some(count) = self.count else {
            return None;
        };
        let left = count.end.saturating_sub(self.now.ms);
        let seconds = left.saturating_add(999).checked_div(1000).unwrap_or(0);
        let seconds = if seconds > count.all as u64 {
            count.all
        } else {
            // Not more than `all`.
            seconds as u32
        };
        Some(if seconds < 1 { 1 } else { seconds })
    }

    /// When [`Model::pass`] has something to do next, by [`Now::ms`]. It is always later
    /// than the last call.
    pub fn due(&self) -> Option<u64> {
        let mut due: Option<u64> = None;
        let now = self.now.ms;
        let mut i = 0;
        while i < self.errands.len() {
            if let Some(errand) = self.errands.get(i) {
                if let Some(until) = errand.until {
                    due = sooner(due, until);
                }
            }
            i = i.saturating_add(1);
        }
        if let Some(gone) = self.gone {
            due = sooner(due, gone);
        }
        if let Some(count) = self.count {
            // When the shown second changes.
            let left = count.end.saturating_sub(now);
            let into = left.saturating_sub(1).checked_rem(1000).unwrap_or(0);
            due = sooner(due, now.saturating_add(into).saturating_add(1));
        }
        if self.open && self.service == Service::Well {
            // A shown time changes with the minute.
            let into = self.now.utc.rem_euclid(crate::clock::MINUTE);
            let left = crate::clock::MINUTE.saturating_sub(into);
            // Between 1 and 60000.
            due = sooner(due, now.saturating_add(left as u64));
            // And nothing follows any more from one that is old.
            let fresh = crate::charge::OLD.saturating_sub(self.age());
            if self.battery.is_some() && fresh > 0 {
                due = sooner(due, now.saturating_add(fresh as u64));
            }
        }
        if let Some(at) = self.sums_at() {
            due = sooner(due, at);
        }
        if let Some(at) = self.past_at() {
            due = sooner(due, at);
        }
        match due {
            Some(due) if due <= now => Some(now.saturating_add(1)),
            due => due,
        }
    }
}

/// The earlier of the two.
fn sooner(a: Option<u64>, b: u64) -> Option<u64> {
    match a {
        Some(a) if a < b => Some(a),
        _ => Some(b),
    }
}
