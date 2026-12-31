//! The charge: what the battery is doing, when that ends, and what it passes on the way.
//!
//! The daemon foretells the end and the way there. Everything ahead lies on that way, which
//! is straight between the points that are told; no forecast is made here.

use crate::clock::{MINUTE, share, within};
use crate::model::Model;
use crate::seam::{Battery, Bend, Does, Mode, Outlook, Reserve};

/// A reading is old after so long.
pub const OLD: i64 = 180_000;
/// Less than this is no flow, in milliwatts.
pub const STILL: i64 = 300;

/// What the battery does.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Doing {
    /// There is none.
    None,
    /// It is being calibrated.
    Calibrating,
    /// It is plugged in, and the charge still falls.
    Draining,
    /// It charges to 100% this one time.
    Once,
    /// It gives.
    OnBattery,
    /// The owner has paused charging.
    Paused,
    /// It takes.
    Charging,
    /// It is full.
    Full,
    /// It has reached this limit.
    Stopped(u32),
    /// It is between the limits.
    Between,
    /// Nobody knows why it does not charge.
    Waiting,
}

/// What is passed on the way.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Mile {
    /// The low level.
    Low,
    /// The critical level.
    Critical,
    /// Here it hibernates by itself.
    Hibernate,
    /// The end.
    End,
}

/// Something that comes.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Ahead {
    /// What.
    pub mile: Mile,
    /// At this charge.
    pub percent: u32,
    /// At this moment.
    pub at: i64,
    /// It will not happen: something blocks it, or it was cancelled.
    pub vain: bool,
}

/// Which level the charge is at, whether that is on or not.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
#[expect(missing_docs, reason = "the names say it")]
pub enum Zone {
    Normal,
    Low,
    Critical,
}

/// How a level that hibernates stands.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Guard {
    /// The computer cannot.
    Cannot,
    /// It can, but it is not known whether and where it will.
    NotKnown,
    /// It is off.
    Off,
    /// Something blocks it.
    Blocked,
    /// It was cancelled for this time.
    Spared,
    /// It will.
    On,
}

/// The end of the way, as a moment.
fn end_of(battery: &Battery) -> Option<(u32, i64)> {
    match battery.outlook {
        Outlook::Ends { target, seconds } => {
            let way = (seconds as i64).saturating_mul(1000);
            Some((target, battery.read.saturating_add(way)))
        }
        _ => None,
    }
}

/// When a point of the way is reached.
fn moment(battery: &Battery, step: &Bend) -> i64 {
    let way = (step.seconds as i64).saturating_mul(1000);
    battery.read.saturating_add(way)
}

/// Is `here` between these two, or one of them?
fn between_both(here: i64, one: i64, other: i64) -> bool {
    let (low, high) = if one < other {
        (one, other)
    } else {
        (other, one)
    };
    here >= low && here <= high
}

impl Model {
    /// How old the reading is, in milliseconds.
    pub fn age(&self) -> i64 {
        match &self.battery {
            Some(battery) => {
                let age = self.now.utc.saturating_sub(battery.read);
                if age < 0 { 0 } else { age }
            }
            None => 0,
        }
    }

    /// Is the reading so old that nothing follows from it?
    pub fn is_old(&self) -> bool {
        self.battery.is_some() && self.age() >= OLD
    }

    /// Does the flow go out though the computer is plugged in?
    pub fn is_draining(&self) -> bool {
        match &self.battery {
            Some(battery) => {
                let out = match battery.flow {
                    Some(flow) => flow <= 0_i64.saturating_sub(STILL),
                    None => false,
                };
                battery.plugged && out && !self.is_calibrating()
            }
            None => false,
        }
    }

    /// Is one of the packs being calibrated?
    pub fn is_calibrating(&self) -> bool {
        let Some(battery) = &self.battery else {
            return false;
        };
        let mut i = 0;
        while i < battery.packs.len() {
            if let Some(pack) = battery.packs.get(i) {
                if pack.calibrates.is_some() {
                    return true;
                }
            }
            i = i.saturating_add(1);
        }
        false
    }

    /// What the battery does.
    pub fn doing(&self) -> Doing {
        let Some(battery) = &self.battery else {
            return Doing::None;
        };
        let (mut once, mut paused) = (false, false);
        if let Some(pack) = self.this() {
            once = pack.once;
            paused = pack.paused;
        }
        let charges = match battery.flow {
            Some(flow) => flow >= STILL,
            None => false,
        };
        if self.is_calibrating() {
            return Doing::Calibrating;
        }
        if self.is_draining() {
            return Doing::Draining;
        }
        if !battery.plugged {
            return Doing::OnBattery;
        }
        if once && !paused {
            return Doing::Once;
        }
        if paused {
            return Doing::Paused;
        }
        if charges {
            return Doing::Charging;
        }
        if battery.percent >= 100 {
            return Doing::Full;
        }
        if self.is_protected() {
            if let Some((resume, stop)) = self.keeps() {
                if battery.percent >= stop {
                    return Doing::Stopped(stop);
                }
                if battery.percent >= resume {
                    return Doing::Between;
                }
            }
        }
        Doing::Waiting
    }

    /// The charge at which charging stops.
    pub fn goal(&self) -> u32 {
        let once = match self.this() {
            Some(pack) => pack.once,
            None => false,
        };
        if once || self.is_calibrating() || !self.is_protected() {
            return 100;
        }
        match self.keeps() {
            Some((_, stop)) => stop,
            None => 100,
        }
    }

    /// The end of the way: its charge and its moment. `None` while nobody can say.
    pub fn end(&self) -> Option<(u32, i64)> {
        let Some(battery) = &self.battery else {
            return None;
        };
        if self.is_old() || self.is_calibrating() {
            return None;
        }
        end_of(battery)
    }

    /// How long it is until then, in milliseconds.
    pub fn left(&self) -> Option<i64> {
        match self.end() {
            Some((_, at)) => Some(within(at.saturating_sub(self.now.utc), 0, i64::MAX)),
            None => None,
        }
    }

    /// When a charge on the way is reached. `None` if that should have been by now.
    pub fn reaches(&self, percent: u32) -> Option<i64> {
        let (Some(battery), Some((target, at))) = (&self.battery, self.end()) else {
            return None;
        };
        let here = percent as i64;
        let (mut from, mut begins) = (battery.percent as i64, battery.read);
        if !between_both(here, from, target as i64) || here == from {
            return None;
        }
        // The piece of the way on which it is.
        let (mut to, mut ends) = (target as i64, at);
        let mut i = 0;
        while let Some(step) = battery.way.get(i) {
            let (percent, moment) = (step.percent as i64, moment(battery, step));
            if between_both(here, from, percent) {
                (to, ends) = (percent, moment);
                break;
            }
            (from, begins) = (percent, moment);
            i = i.saturating_add(1);
        }
        let long = ends.saturating_sub(begins);
        let part = share(long, here.saturating_sub(from), to.saturating_sub(from));
        let when = begins.saturating_add(part);
        if when > self.now.utc {
            Some(when)
        } else {
            None
        }
    }

    /// The points between now and the end by which the way bends: each a moment and its
    /// charge. None if the way is straight, or if there is none.
    pub fn bends(&self) -> Vec<(i64, u32)> {
        let mut all: Vec<(i64, u32)> = Vec::new();
        let (Some(battery), Some(_)) = (&self.battery, self.end()) else {
            return all;
        };
        let mut i = 0;
        while let Some(step) = battery.way.get(i) {
            let at = moment(battery, step);
            if at > self.now.utc {
                all.push((at, step.percent));
            }
            i = i.saturating_add(1);
        }
        all
    }

    /// Which level the charge is at. When plugged in, none.
    pub fn zone(&self) -> Zone {
        let (Some(battery), Some(levels)) = (&self.battery, self.levels()) else {
            return Zone::Normal;
        };
        if battery.plugged {
            Zone::Normal
        } else if battery.percent <= levels.critical.at {
            Zone::Critical
        } else if battery.percent <= levels.low.at {
            Zone::Low
        } else {
            Zone::Normal
        }
    }

    /// The same, but only a level that is on.
    pub fn level(&self) -> Zone {
        let Some(levels) = self.levels() else {
            return Zone::Normal;
        };
        match self.zone() {
            Zone::Low if levels.low.on => Zone::Low,
            Zone::Critical if levels.critical.on => Zone::Critical,
            _ => Zone::Normal,
        }
    }

    /// How hibernating by itself stands, if it would be as in `reserve`.
    pub fn guard(&self, reserve: &Reserve) -> Guard {
        let Some(sleep) = &self.sleep else {
            return Guard::Cannot;
        };
        if sleep.hibernate == crate::seam::Can::No {
            Guard::Cannot
        } else if !reserve.on {
            Guard::Off
        } else if sleep.awake || sleep.block.is_some() {
            Guard::Blocked
        } else if sleep.spared && self.count.is_none() && self.spares(reserve) {
            Guard::Spared
        } else {
            Guard::On
        }
    }

    /// Is this the level at which it was cancelled?
    fn spares(&self, reserve: &Reserve) -> bool {
        match &self.sleep {
            Some(sleep) => match sleep.reserve {
                Some(told) => told.at == reserve.at,
                None => false,
            },
            None => false,
        }
    }

    /// What is passed on the way, the next first. The end is the last. What should have been
    /// passed by now does not come any more, although no reading has shown it yet; when that
    /// is the end, nothing comes.
    pub fn ahead(&self) -> Vec<Ahead> {
        let mut all: Vec<Ahead> = Vec::new();
        let (Some(battery), Some((target, at))) = (&self.battery, self.end()) else {
            return all;
        };
        if target == battery.percent || at <= self.now.utc {
            return all;
        }
        // Plugged in, the levels do nothing.
        if !battery.plugged && target < battery.percent {
            if let Some(levels) = self.levels() {
                if levels.low.on {
                    self.pass_mile(Mile::Low, levels.low.at, false, &mut all);
                }
                if levels.critical.on {
                    self.pass_mile(Mile::Critical, levels.critical.at, false, &mut all);
                }
            }
            if let Some(reserve) = self.reserve() {
                let guard = self.guard(&reserve);
                if guard != Guard::Cannot && guard != Guard::Off {
                    let vain = guard != Guard::On;
                    self.pass_mile(Mile::Hibernate, reserve.at, vain, &mut all);
                }
            }
        }
        all.push(Ahead {
            mile: Mile::End,
            percent: target,
            at,
            vain: false,
        });
        all
    }

    /// Puts a level into the list, in the order of the way, if it lies on it.
    fn pass_mile(&self, mile: Mile, percent: u32, vain: bool, all: &mut Vec<Ahead>) {
        let (Some(battery), Some(at)) = (&self.battery, self.reaches(percent)) else {
            return;
        };
        if percent >= battery.percent {
            return;
        }
        let new = Ahead {
            mile,
            percent,
            at,
            vain,
        };
        // Those at a higher charge come before it.
        let mut place = 0;
        while place < all.len() {
            match all.get(place) {
                Some(other) if other.percent >= percent => {}
                _ => break,
            }
            place = place.saturating_add(1);
        }
        if place <= all.len() {
            all.insert(place, new);
        }
    }

    /// The mode the levels and the owner ask for.
    pub fn mode_wanted(&self) -> Option<Mode> {
        match &self.modes {
            Some(modes) if !modes.follows => Some(modes.picked),
            _ => self.mode_followed(),
        }
    }

    /// The mode there would be if the levels switched, also while they do not.
    pub(crate) fn mode_followed(&self) -> Option<Mode> {
        let Some(modes) = &self.modes else {
            return None;
        };
        let Some(levels) = self.levels() else {
            return Some(modes.picked);
        };
        let does = match self.zone() {
            Zone::Normal => Does::Keep,
            Zone::Low => done_at(&levels.low),
            Zone::Critical => done_at(&levels.critical),
        };
        Some(match does {
            Does::Use(mode) => mode,
            Does::Keep => modes.picked,
        })
    }
}

/// What a level does to the mode. One that is off does nothing.
pub fn done_at(level: &crate::seam::Level) -> Does {
    if level.on { level.does } else { Does::Keep }
}

/// Whole minutes until something, at least one.
pub fn minutes(ms: i64) -> i64 {
    let minutes = ms.checked_div(MINUTE).unwrap_or(0);
    if minutes < 1 { 1 } else { minutes }
}
