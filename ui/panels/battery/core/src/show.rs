//! What there is to show and to say, as facts. The view has the words for them.

use crate::charge::{Guard, Zone, done_at};
use crate::model::{Kind, Model, Page, Row, Trouble};
use crate::seam::{
    Battery, Can, Cause, Does, Idle, Levels, Lid, Limits, Mode, Outlook, Pack, PackId, Phase,
    Reserve, Rest, Span, Tune, Want,
};
use crate::used::{Sums, percent_of};

/// What the owner can want.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Wish {
    /// The limits of the shown pack on or off.
    Protect,
    /// These limits: resume and stop.
    Limits(u32, u32),
    /// To 100% this one time.
    Once,
    /// Pauses charging, or lets it go on.
    Pause,
    /// Calibrates, or stops that; cancels hibernating while that is counted.
    Calibrate,
    /// Stops what counts or calibrates.
    Stop,
    /// This mode.
    Mode(Mode),
    /// The levels switch the mode again.
    Follow,
    /// A switch of the hardware.
    Tune(Tune, bool),
    /// These levels.
    Levels(Levels),
    /// Hibernating by itself.
    Reserve(Reserve),
    /// Idle times and the lid.
    Idle(Idle),
    /// Locks or sleeps.
    Rest(Rest),
    /// Keeps it awake, or not any more.
    Awake,
    /// Reads everything again.
    Read,
    /// Tries again what has failed.
    Again,
    /// Leaves it.
    Drop,
}

/// Why something cannot be done now.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Why {
    /// The daemon does not answer.
    Down,
    /// It went away a moment ago.
    Away,
    /// Nothing was told yet.
    NothingYet,
    /// There is no battery.
    NoBattery,
    /// The battery has no limits.
    NoLimits,
    /// Something is being set in it.
    Busy,
    /// It is being calibrated.
    Calibrating,
    /// It is to charge to 100%, and charging is paused.
    OncePaused,
    /// It charges to 100% already.
    OnceAlready,
    /// It is not plugged in.
    PlugFirst,
    /// No limit is on.
    NoLimitOn,
    /// Charging cannot be paused.
    NoPause,
    /// It cannot be calibrated.
    NoCalibrate,
    /// The power service does not answer.
    NoModes,
    /// An application holds a mode.
    Held,
    /// This mode is being switched on.
    Switching(Mode),
    /// The levels switch the mode already.
    LevelsOn,
    /// The mode is in use.
    InUse,
    /// This computer does not have this switch.
    NoTune,
    /// Nothing sleeps by itself here.
    NoIdle,
    /// The number cannot be.
    NoNumber,
    /// What is set now is not known.
    NotKnown,
    /// No answer came the last time.
    Unanswered,
    /// This is under way.
    Resting(Rest),
    /// The computer cannot.
    Cannot(Rest),
    /// An application blocks it.
    Blocked,
    /// The owner keeps it awake.
    Awake,
    /// Nothing counts or calibrates.
    NothingToStop,
    /// Nothing has failed.
    NothingFailed,
    /// Everything is being read again.
    Reading,
    /// The last one of this kind is still being saved.
    Saving,
}

/// Something that has failed and can be tried again.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Failure {
    /// The owner asked for it.
    Asked(Trouble),
    /// A level should have switched the mode.
    Stuck,
}

/// Something to say.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Word {
    /// It cannot be done now.
    Why(Why),
    /// A message shows that it was done.
    Done(Want),
    /// It was refused; or, if `true`, nobody knows whether it was done.
    Failed(Want, bool),
    /// It is left as it is.
    Dropped(Want, bool),
    /// The battery took other limits.
    Took(PackId, u32, u32),
    /// The charge has reached a level.
    Reached(Zone),
    /// A countdown has begun.
    Counts,
    /// It has ended.
    TimeUp,
    /// Everything was read again.
    Read,
    /// It was not.
    NotRead,
    /// The daemon does not answer any more.
    Gone,
    /// It does again.
    Back,
}

/// What stands at the right end of the battery's row, beside the charge.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum BatteryEnd {
    /// Something is being set.
    Setting,
    /// It is being calibrated.
    Calibrating,
    /// Charging is paused.
    Paused,
    /// It charges to 100% once.
    Once,
    /// It still keeps to these limits.
    Holds(u32, u32),
    /// The reading is so old, in milliseconds.
    Old(i64),
    /// It has so long left, in milliseconds.
    Left(i64),
    /// Nobody knows yet how long.
    Estimating,
    /// Nothing.
    Empty,
}

/// What stands at the right end of a mode's row.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum ModeEnd {
    /// The service does not answer.
    NotAvailable,
    /// It was asked for.
    Asked,
    /// It is on, but limited.
    Limited(Cause),
    /// An application holds it.
    Held,
    /// It is on.
    InUse,
    /// A level switches to it at this charge.
    ComesAt(u32),
    /// Nothing.
    Empty,
}

/// What stands at the right end of the rows for locking and sleeping, before the key.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
#[expect(missing_docs, reason = "the names say it")]
pub enum RestEnd {
    Counts(u32),
    Asked,
    NotKnown,
    NotPossible,
    Blocked,
    Empty,
}

/// How the levels stand to the mode.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum ByCharge {
    /// The service does not answer.
    NotPossible,
    /// Both levels are off.
    Off,
    /// They only tell.
    TellsOnly,
    /// They wait, for the owner has picked a mode or an application holds one.
    Waits,
    /// They could not switch it.
    Failed,
    /// They do.
    Switches,
}

/// The mode at the charges between two others.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Band {
    /// From this charge down.
    pub from: u32,
    /// To this one.
    pub to: u32,
    /// The mode, if it is known.
    pub mode: Option<Mode>,
    /// Whose it is.
    pub by: Zone,
    /// The level leaves the mode as it is.
    pub keeps: bool,
    /// The level should switch, and does not now.
    pub waits: bool,
}

/// The line at the bottom.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Bottom {
    /// The daemon does not answer.
    Down,
    /// Nothing was told yet.
    New,
    /// So many seconds until it hibernates; perhaps something blocks that.
    Counts(u32),
    /// It waits for a password.
    Password,
    /// This is under way.
    Resting(Rest),
    /// The battery takes this.
    Setting(Want),
    /// This mode is being switched on.
    Switching(Mode),
    /// This is being saved.
    Saving(Want),
    /// Nobody knows whether this was done.
    Unknown(Want),
    /// This was refused.
    Refused(Want),
    /// A level could not switch to this mode.
    Stuck(Mode),
    /// It is being calibrated.
    Calibrating(Phase),
    /// The reading is so old, in milliseconds.
    Old(i64),
    /// None of these: something about the row and the tab.
    Rest,
}

/// The health of a pack in per cent, if it is known.
pub fn health(pack: &Pack) -> Option<i64> {
    match (pack.full, pack.new) {
        (Some(full), Some(new)) => Some(percent_of(full, new)),
        _ => None,
    }
}

/// What is in all packs, and what they hold. `None` if one of them does not tell.
pub fn energies(battery: &Battery) -> Option<(i64, i64)> {
    let (mut energy, mut full) = (0_i64, 0_i64);
    let mut i = 0;
    while i < battery.packs.len() {
        if let Some(pack) = battery.packs.get(i) {
            let (Some(has), Some(holds)) = (pack.energy, pack.full) else {
                return None;
            };
            energy = energy.saturating_add(has);
            full = full.saturating_add(holds);
        }
        i = i.saturating_add(1);
    }
    if full > 0 { Some((energy, full)) } else { None }
}

impl Model {
    /// The rows of the list.
    pub fn rows(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = Vec::new();
        if self.has_row(Row::Battery) {
            rows.push(Row::Battery);
            rows.push(Row::Mode(Mode::Saver));
            rows.push(Row::Mode(Mode::Balanced));
            rows.push(Row::Mode(Mode::Performance));
        }
        rows.push(Row::Rest(Rest::Lock));
        rows.push(Row::Rest(Rest::Suspend));
        rows.push(Row::Rest(Rest::Hibernate));
        rows
    }

    /// The right end of the battery's row.
    pub fn battery_end(&self) -> BatteryEnd {
        if self.is_busy(Kind::Battery) {
            return BatteryEnd::Setting;
        }
        if self.is_calibrating() {
            return BatteryEnd::Calibrating;
        }
        if let Some(pack) = self.this() {
            if pack.paused {
                return BatteryEnd::Paused;
            }
            if pack.once {
                return BatteryEnd::Once;
            }
        }
        if let Some((resume, stop)) = self.holds() {
            return BatteryEnd::Holds(resume, stop);
        }
        if self.is_old() {
            return BatteryEnd::Old(self.age());
        }
        if self.is_estimating() {
            return BatteryEnd::Estimating;
        }
        match self.left() {
            Some(left) => BatteryEnd::Left(left),
            None => BatteryEnd::Empty,
        }
    }

    /// Does the daemon not know yet how long it takes?
    pub fn is_estimating(&self) -> bool {
        match &self.battery {
            Some(battery) => {
                battery.outlook == Outlook::Estimating && !self.is_old() && !self.is_calibrating()
            }
            None => false,
        }
    }

    /// The limits the battery still keeps to while others are asked for.
    pub fn holds(&self) -> Option<(u32, u32)> {
        self.holds_of(self.pack)
    }

    /// The same of any pack.
    pub fn holds_of(&self, id: PackId) -> Option<(u32, u32)> {
        match self.limits_of(id) {
            Some(limits) if limits.on => limits.holds,
            _ => None,
        }
    }

    /// Do the limits count now?
    pub fn limits_count(&self) -> bool {
        let once = match self.this() {
            Some(pack) => pack.once,
            None => false,
        };
        self.is_protected() && !once && !self.is_calibrating()
    }

    /// The level that switches to this mode, by its charge.
    pub fn comes_at(&self, mode: Mode) -> Option<u32> {
        let Some(levels) = self.levels() else {
            return None;
        };
        if done_at(&levels.low) == Does::Use(mode) && levels.critical.at < levels.low.at {
            Some(levels.low.at)
        } else if done_at(&levels.critical) == Does::Use(mode) {
            Some(levels.critical.at)
        } else {
            None
        }
    }

    /// The mode that is on.
    pub fn mode_on(&self) -> Option<Mode> {
        match &self.modes {
            Some(modes) => Some(modes.on),
            None => None,
        }
    }

    /// The right end of a mode's row.
    pub fn mode_end(&self, mode: Mode) -> ModeEnd {
        let Some(modes) = &self.modes else {
            return ModeEnd::NotAvailable;
        };
        if self.switching() == Some(mode) {
            return ModeEnd::Asked;
        }
        if modes.on == mode {
            return if let Some(cause) = modes.limited {
                ModeEnd::Limited(cause)
            } else if modes.held.is_some() {
                ModeEnd::Held
            } else {
                ModeEnd::InUse
            };
        }
        match self.comes_at(mode) {
            Some(at) => ModeEnd::ComesAt(at),
            None => ModeEnd::Empty,
        }
    }

    /// The right end of the rows for locking and sleeping.
    pub fn rest_end(&self, rest: Rest) -> RestEnd {
        if let (Rest::Hibernate, Some(seconds)) = (rest, self.counts()) {
            return RestEnd::Counts(seconds);
        }
        if self.resting() == Some(rest) {
            return RestEnd::Asked;
        }
        if self.is_unanswered(rest) {
            return RestEnd::NotKnown;
        }
        if self.can(rest) == Can::No && self.sleep.is_some() {
            return RestEnd::NotPossible;
        }
        if self.blocks(rest).is_some() {
            return RestEnd::Blocked;
        }
        RestEnd::Empty
    }

    /// Did no answer come when this was asked for?
    pub fn is_unanswered(&self, rest: Rest) -> bool {
        match self.trouble {
            Some(trouble) => trouble.unknown && trouble.want == Want::Rest(rest),
            None => false,
        }
    }

    /// Does one of the levels switch the mode?
    pub fn levels_switch(&self) -> bool {
        match self.levels() {
            Some(levels) => {
                done_at(&levels.low) != Does::Keep || done_at(&levels.critical) != Does::Keep
            }
            None => false,
        }
    }

    /// Do the levels wait, for the owner has picked a mode?
    pub fn levels_wait(&self) -> bool {
        match &self.modes {
            Some(modes) => !modes.follows && self.levels_switch(),
            None => false,
        }
    }

    /// How the levels stand to the mode.
    pub fn by_charge(&self) -> ByCharge {
        let Some(modes) = &self.modes else {
            return ByCharge::NotPossible;
        };
        if !self.levels_switch() {
            let any = match self.levels() {
                Some(levels) => levels.low.on || levels.critical.on,
                None => false,
            };
            return if any {
                ByCharge::TellsOnly
            } else {
                ByCharge::Off
            };
        }
        if modes.held.is_some() || !modes.follows {
            ByCharge::Waits
        } else if modes.stuck && !self.is_busy(Kind::Mode) {
            ByCharge::Failed
        } else {
            ByCharge::Switches
        }
    }

    /// Is the mode something else than one would expect, so that it has to be said?
    pub fn is_mode_odd(&self) -> bool {
        let Some(modes) = &self.modes else {
            return true;
        };
        let by = self.by_charge();
        modes.on != modes.picked || by == ByCharge::Waits || by == ByCharge::Failed
    }

    /// The mode at every charge, from full to empty. Never fewer than three bands; one can
    /// be empty.
    pub fn bands(&self) -> Vec<Band> {
        let mut bands: Vec<Band> = Vec::new();
        let Some(levels) = self.levels() else {
            return bands;
        };
        let picked = match &self.modes {
            Some(modes) => Some(modes.picked),
            None => None,
        };
        let by = self.by_charge();
        let never = by == ByCharge::Waits || by == ByCharge::NotPossible;
        bands.push(Band {
            from: 100,
            to: levels.low.at,
            mode: picked,
            by: Zone::Normal,
            keeps: false,
            waits: false,
        });
        let zone = self.zone();
        bands.push(band(
            levels.low.at,
            levels.critical.at,
            done_at(&levels.low),
            picked,
            Zone::Low,
            never || by == ByCharge::Failed && zone == Zone::Low,
        ));
        bands.push(band(
            levels.critical.at,
            0,
            done_at(&levels.critical),
            picked,
            Zone::Critical,
            never || by == ByCharge::Failed && zone == Zone::Critical,
        ));
        bands
    }

    /// Will it hibernate by itself at the set level?
    pub fn reserve_guard(&self) -> Guard {
        match self.reserve() {
            Some(reserve) => self.guard(&reserve),
            None if self.cannot_hibernate() => Guard::Cannot,
            None => Guard::NotKnown,
        }
    }

    /// The idle times that count now.
    pub fn times_now(&self) -> Option<Span> {
        let Some(times) = self.times() else {
            return None;
        };
        let plugged = match &self.battery {
            Some(battery) => battery.plugged,
            None => true,
        };
        if plugged && (!times.same || self.battery.is_none()) {
            Some(times.plugged)
        } else {
            Some(times.battery)
        }
    }

    /// The line at the bottom.
    pub fn bottom(&self) -> Bottom {
        if self.is_down() {
            return Bottom::Down;
        }
        let Some(sleep) = &self.sleep else {
            return Bottom::New;
        };
        if let Some(seconds) = self.counts() {
            return Bottom::Counts(seconds);
        }
        if let Some(rest) = self.resting() {
            return if sleep.password {
                Bottom::Password
            } else {
                Bottom::Resting(rest)
            };
        }
        if let Some(errand) = self.errand(Kind::Battery) {
            return Bottom::Setting(errand.ask.want);
        }
        if let Some(mode) = self.switching() {
            return Bottom::Switching(mode);
        }
        if let Some(want) = self.saving() {
            return Bottom::Saving(want);
        }
        match self.failure() {
            Some(Failure::Asked(trouble)) if trouble.unknown => {
                return Bottom::Unknown(trouble.want);
            }
            Some(Failure::Asked(trouble)) => return Bottom::Refused(trouble.want),
            Some(Failure::Stuck) => {
                if let Some(mode) = self.mode_wanted() {
                    return Bottom::Stuck(mode);
                }
            }
            None => {}
        }
        if let Some(phase) = self.phase() {
            return Bottom::Calibrating(phase);
        }
        if self.is_old() {
            return Bottom::Old(self.age());
        }
        Bottom::Rest
    }

    /// What is being saved.
    fn saving(&self) -> Option<Want> {
        let kinds = [
            Kind::Idle,
            Kind::Levels,
            Kind::Reserve,
            Kind::Tune,
            Kind::Awake,
            Kind::Spare,
        ];
        let mut i = 0;
        while i < kinds.len() {
            if let Some(kind) = kinds.get(i) {
                if let Some(errand) = self.errand(*kind) {
                    return Some(errand.ask.want);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// How far the calibration has come.
    pub fn phase(&self) -> Option<Phase> {
        let Some(battery) = &self.battery else {
            return None;
        };
        let mut i = 0;
        while i < battery.packs.len() {
            if let Some(pack) = battery.packs.get(i) {
                if let Some(phase) = pack.calibrates {
                    return Some(phase);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Does the battery ask for attention?
    pub fn is_worrying(&self) -> bool {
        self.level() != Zone::Normal || self.is_draining()
    }

    /// Is the energy not to be had here?
    pub fn has_no_sums(&self) -> bool {
        match &self.used {
            Some((_, used)) => *used == Sums::Failed,
            None => false,
        }
    }

    /// Is there such a row? Before anything was told all of them are there.
    pub fn has_row(&self, row: Row) -> bool {
        match row {
            Row::Rest(_) => true,
            _ => self.battery.is_some() || self.sleep.is_none(),
        }
    }

    /// May this tab be opened from the chosen row?
    pub fn has_page(&self, page: Page) -> bool {
        match page {
            Page::First => true,
            Page::Levels => self.battery.is_some(),
            Page::Used | Page::Health => self.battery.is_some() && self.row == Row::Battery,
        }
    }

    /// The limits that were told and hold on, if a request for others is under way.
    pub fn limits_told(&self) -> Option<Limits> {
        match self.this() {
            Some(pack) => pack.limits,
            None => None,
        }
    }

    /// How many days ago a moment is on the clock on the wall. Negative for one to come.
    pub fn days_ago(&self, at: i64) -> i64 {
        let today = crate::clock::day_of(crate::clock::local(self.now.utc, self.now.offset));
        let day = crate::clock::day_of(crate::clock::local(at, self.now.offset));
        today.saturating_sub(day)
    }
}

/// The band of a level.
fn band(from: u32, to: u32, does: Does, picked: Option<Mode>, by: Zone, waits: bool) -> Band {
    let (mode, keeps) = match does {
        Does::Use(mode) => (Some(mode), false),
        Does::Keep => (picked, true),
    };
    Band {
        from,
        to,
        mode,
        by,
        keeps,
        waits: waits && !keeps,
    }
}

/// Does closing the lid use [`Span::more`]?
pub fn lid_uses_more(idle: &Idle) -> bool {
    idle.lid == Lid::Both
}
