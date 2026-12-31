//! What the owner wants: why it cannot be done now, or what is asked for it.

use crate::charge::Zone;
use crate::idle::{can_be, is_soon, pair};
use crate::levels::{levels_fit, limits_rule, reserve_fits};
use crate::model::{Count, Kind, Model, Trouble, kind};
use crate::news::Turn;
use crate::seam::{Can, Does, Idle, Levels, Lid, Mode, Now, Rest, Tune, Tunes, Want};
use crate::show::{Failure, Why, Wish, Word};

/// How a switch of the hardware stands.
pub fn tune_of(tunes: &Tunes, tune: Tune) -> Option<bool> {
    match tune {
        Tune::Adaptive => tunes.adaptive,
        Tune::Trickle => tunes.trickle,
        Tune::Screen => tunes.screen,
        Tune::Graphics => tunes.graphics,
    }
}

impl Model {
    /// The mode that is being switched to.
    pub fn switching(&self) -> Option<Mode> {
        match self.errand(Kind::Mode) {
            Some(errand) => match errand.ask.want {
                Want::Mode(mode) => Some(mode),
                _ => self.followed(),
            },
            None => None,
        }
    }

    /// The mode the levels would switch to if they did.
    fn followed(&self) -> Option<Mode> {
        let Some(modes) = &self.modes else {
            return None;
        };
        let Some(levels) = self.levels() else {
            return Some(modes.picked);
        };
        let does = match self.zone() {
            Zone::Normal => crate::seam::Does::Keep,
            Zone::Low => crate::charge::done_at(&levels.low),
            Zone::Critical => crate::charge::done_at(&levels.critical),
        };
        Some(match does {
            crate::seam::Does::Use(mode) => mode,
            crate::seam::Does::Keep => modes.picked,
        })
    }

    /// The way of sleeping, or locking, that is under way.
    pub fn resting(&self) -> Option<Rest> {
        if let Some(sleep) = &self.sleep {
            if let Some(rest) = sleep.doing {
                return Some(rest);
            }
        }
        match self.errand(Kind::Rest) {
            Some(errand) => match errand.ask.want {
                Want::Rest(rest) => Some(rest),
                _ => None,
            },
            None => None,
        }
    }

    /// Whether the computer can do it.
    pub fn can(&self, rest: Rest) -> Can {
        match (&self.sleep, rest) {
            (_, Rest::Lock) => Can::Yes,
            (Some(sleep), Rest::Suspend) => sleep.suspend,
            (Some(sleep), Rest::Hibernate) => sleep.hibernate,
            (None, _) => Can::No,
        }
    }

    /// What blocks it: [`Why::Awake`] or [`Why::Blocked`]. Nothing blocks locking.
    pub fn blocks(&self, rest: Rest) -> Option<Why> {
        let Some(sleep) = &self.sleep else {
            return None;
        };
        if rest == Rest::Lock {
            None
        } else if sleep.awake {
            Some(Why::Awake)
        } else if sleep.block.is_some() {
            Some(Why::Blocked)
        } else {
            None
        }
    }

    /// What has failed and can be tried again.
    pub fn failure(&self) -> Option<Failure> {
        if let Some(trouble) = self.trouble {
            return Some(Failure::Asked(trouble));
        }
        if self.is_busy(Kind::Mode) {
            return None;
        }
        match &self.modes {
            Some(modes) if modes.stuck => Some(Failure::Stuck),
            _ => None,
        }
    }

    /// What a wish asks for. `None` if there is nothing to ask.
    fn want_of(&self, wish: Wish) -> Option<Want> {
        let pack = self.pack;
        match wish {
            Wish::Protect => Some(Want::Protect(pack, !self.is_protected())),
            Wish::Limits(resume, stop) => Some(Want::Limits(pack, resume, stop)),
            Wish::Once => Some(Want::Once(pack)),
            Wish::Pause => {
                let paused = match self.this() {
                    Some(pack) => pack.paused,
                    None => false,
                };
                Some(Want::Pause(pack, !paused))
            }
            Wish::Calibrate => {
                if self.count.is_some() {
                    Some(Want::Spare)
                } else {
                    let mut about = pack;
                    let calibrates = self.is_calibrating();
                    if let (true, Some(id)) = (calibrates, self.calibrated()) {
                        about = id;
                    }
                    Some(Want::Calibrate(about, !calibrates))
                }
            }
            Wish::Stop => {
                if self.count.is_some() || self.is_calibrating() {
                    self.want_of(Wish::Calibrate)
                } else {
                    None
                }
            }
            Wish::Mode(mode) => Some(Want::Mode(mode)),
            Wish::Follow => Some(Want::Follow),
            Wish::Tune(tune, on) => Some(Want::Tune(tune, on)),
            Wish::Levels(levels) => Some(Want::Levels(levels)),
            Wish::Reserve(reserve) => Some(Want::Reserve(reserve)),
            Wish::Idle(idle) => Some(Want::Idle(idle)),
            Wish::Rest(rest) => Some(Want::Rest(rest)),
            Wish::Awake => {
                let awake = match &self.sleep {
                    Some(sleep) => sleep.awake,
                    None => false,
                };
                Some(Want::Awake(!awake))
            }
            Wish::Read => Some(Want::Read),
            Wish::Again => match self.failure() {
                Some(Failure::Asked(trouble)) => Some(trouble.want),
                Some(Failure::Stuck) => Some(Want::Follow),
                None => None,
            },
            Wish::Drop => None,
        }
    }

    /// The pack that is being calibrated.
    fn calibrated(&self) -> Option<crate::seam::PackId> {
        let Some(battery) = &self.battery else {
            return None;
        };
        let mut i = 0;
        while i < battery.packs.len() {
            if let Some(pack) = battery.packs.get(i) {
                if pack.calibrates.is_some() {
                    return Some(pack.id);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Why this cannot be done now. `None` if it can.
    pub fn why(&self, wish: Wish) -> Option<Why> {
        if self.is_down() && wish != Wish::Read {
            return Some(Why::Down);
        }
        if wish == Wish::Drop {
            return match self.failure() {
                // Leaving the mode that stayed is a request too.
                Some(Failure::Stuck) if self.gone.is_some() => Some(Why::Away),
                Some(_) => None,
                None => Some(Why::NothingFailed),
            };
        }
        if self.gone.is_some() {
            return Some(Why::Away);
        }
        let Some(want) = self.want_of(wish) else {
            return Some(match wish {
                Wish::Stop => Why::NothingToStop,
                _ => Why::NothingFailed,
            });
        };
        if wish != Wish::Again {
            // One way of sleeping has no answer: first that is settled.
            if let (Want::Rest(rest), Some(trouble)) = (want, self.trouble) {
                if trouble.unknown && trouble.want == Want::Rest(rest) && rest != Rest::Lock {
                    return Some(Why::Unanswered);
                }
            }
            if want == Want::Follow {
                if let Some(modes) = &self.modes {
                    if modes.held.is_none()
                        && !self.is_busy(Kind::Mode)
                        && modes.follows
                        && !modes.stuck
                    {
                        return Some(Why::LevelsOn);
                    }
                }
            }
        }
        self.why_want(&want)
    }

    /// Why this cannot be asked for now.
    fn why_want(&self, want: &Want) -> Option<Why> {
        match want {
            Want::Protect(..)
            | Want::Limits(..)
            | Want::Once(_)
            | Want::Pause(..)
            | Want::Calibrate(..) => self.why_not_battery(want),
            Want::Mode(mode) => {
                if let Some(why) = self.why_no_modes() {
                    return Some(why);
                }
                match &self.modes {
                    Some(modes) if modes.on == *mode => Some(Why::InUse),
                    _ => None,
                }
            }
            Want::Follow => {
                if self.battery.is_none() {
                    Some(Why::NoBattery)
                } else {
                    self.why_no_modes()
                }
            }
            Want::Tune(tune, _) => match &self.modes {
                None => Some(Why::NoModes),
                Some(_) if self.is_busy(Kind::Tune) => Some(Why::Saving),
                Some(modes) if tune_of(&modes.tunes, *tune).is_none() => Some(Why::NoTune),
                Some(_) => None,
            },
            Want::Levels(levels) => {
                if self.battery.is_none() {
                    Some(Why::NoBattery)
                } else if self.is_busy(Kind::Levels) {
                    Some(Why::Saving)
                } else if !levels_fit(levels) {
                    Some(Why::NoNumber)
                } else if self.modes.is_none() && self.is_other_mode(levels) {
                    Some(Why::NoModes)
                } else {
                    None
                }
            }
            Want::Reserve(reserve) => {
                if self.battery.is_none() {
                    Some(Why::NoBattery)
                } else if self.cannot_hibernate() {
                    Some(Why::Cannot(Rest::Hibernate))
                } else if self.is_busy(Kind::Reserve) {
                    Some(Why::Saving)
                } else if self.reserve().is_none() {
                    Some(Why::NotKnown)
                } else if !reserve_fits(reserve) {
                    Some(Why::NoNumber)
                } else {
                    None
                }
            }
            Want::Idle(idle) => {
                if !self.dozes() {
                    Some(Why::NoIdle)
                } else if self.is_busy(Kind::Idle) {
                    Some(Why::Saving)
                } else if !self.fits(idle) {
                    Some(Why::NoNumber)
                } else {
                    self.why_not_lid(idle.lid)
                }
            }
            Want::Rest(rest) => {
                if let Some(rest) = self.resting() {
                    Some(Why::Resting(rest))
                } else if self.can(*rest) == Can::No {
                    Some(Why::Cannot(*rest))
                } else {
                    self.blocks(*rest)
                }
            }
            Want::Awake(_) => {
                if self.sleep.is_none() {
                    Some(Why::NothingYet)
                } else if self.is_busy(Kind::Awake) {
                    Some(Why::Saving)
                } else {
                    None
                }
            }
            Want::Spare => {
                if self.is_busy(Kind::Spare) {
                    Some(Why::Saving)
                } else {
                    None
                }
            }
            Want::Read => {
                if self.is_busy(Kind::Read) {
                    Some(Why::Reading)
                } else {
                    None
                }
            }
            Want::Past | Want::Used(_) => None,
        }
    }

    /// Is a level to switch to a mode that it does not switch to yet?
    fn is_other_mode(&self, levels: &Levels) -> bool {
        let Some(battery) = &self.battery else {
            return false;
        };
        let told = &battery.levels;
        let low = levels.low.does != Does::Keep && levels.low.does != told.low.does;
        let critical = levels.critical.does;
        low || critical != Does::Keep && critical != told.critical.does
    }

    /// Why closing the lid cannot do this. What it does already may stay as it is.
    fn why_not_lid(&self, lid: Lid) -> Option<Why> {
        if let Some(told) = &self.idle {
            if told.lid == lid {
                return None;
            }
        }
        let (suspends, hibernates) = match lid {
            Lid::Suspend => (true, false),
            Lid::Hibernate => (false, true),
            Lid::Both => (true, true),
            _ => (false, false),
        };
        if suspends && self.can(Rest::Suspend) == Can::No {
            Some(Why::Cannot(Rest::Suspend))
        } else if hibernates && self.can(Rest::Hibernate) == Can::No {
            Some(Why::Cannot(Rest::Hibernate))
        } else {
            None
        }
    }

    /// Does the computer hibernate within seven days with these times, or not at all? What
    /// the daemon has already may stay as it is.
    fn fits(&self, idle: &Idle) -> bool {
        if !can_be(&idle.battery) || !can_be(&idle.plugged) {
            return false;
        }
        if self.cannot_hibernate() {
            return true;
        }
        let (mut battery, mut plugged) = (false, false);
        if let Some(told) = &self.idle {
            battery = told.battery == idle.battery;
            plugged = told.plugged == idle.plugged;
        }
        (battery || is_soon(pair(&idle.battery))) && (plugged || is_soon(pair(&idle.plugged)))
    }

    /// Why the mode cannot be switched.
    fn why_no_modes(&self) -> Option<Why> {
        let Some(modes) = &self.modes else {
            return Some(Why::NoModes);
        };
        if modes.held.is_some() {
            Some(Why::Held)
        } else if let Some(mode) = self.switching() {
            Some(Why::Switching(mode))
        } else {
            None
        }
    }

    /// Why nothing can be asked of the battery itself.
    fn why_not_battery(&self, want: &Want) -> Option<Why> {
        let id = match want {
            Want::Protect(id, _)
            | Want::Limits(id, _, _)
            | Want::Once(id)
            | Want::Pause(id, _)
            | Want::Calibrate(id, _) => *id,
            _ => self.pack,
        };
        let (Some(battery), Some(pack)) = (&self.battery, self.pack_of(id)) else {
            return Some(Why::NoBattery);
        };
        let limited = match want {
            Want::Protect(..) | Want::Limits(..) | Want::Once(_) => true,
            _ => false,
        };
        if limited && pack.limits.is_none() {
            return Some(Why::NoLimits);
        }
        if self.is_busy(Kind::Battery) {
            return Some(Why::Busy);
        }
        let stops = match want {
            Want::Calibrate(_, on) => !*on,
            _ => false,
        };
        if self.is_calibrating() && !stops {
            return Some(Why::Calibrating);
        }
        match want {
            Want::Limits(_, resume, stop) => {
                if limits_rule(Some(*resume), Some(*stop)).is_some() {
                    Some(Why::NoNumber)
                } else {
                    None
                }
            }
            Want::Once(_) => {
                let on = match pack.limits {
                    Some(limits) => limits.on,
                    None => false,
                };
                if pack.once {
                    Some(if pack.paused {
                        Why::OncePaused
                    } else {
                        Why::OnceAlready
                    })
                } else if !battery.plugged {
                    Some(Why::PlugFirst)
                } else if !on {
                    Some(Why::NoLimitOn)
                } else {
                    None
                }
            }
            Want::Pause(..) if !pack.may_pause => Some(Why::NoPause),
            Want::Calibrate(_, true) => {
                if !pack.may_calibrate {
                    Some(Why::NoCalibrate)
                } else if !battery.plugged {
                    Some(Why::PlugFirst)
                } else {
                    None
                }
            }
            Want::Calibrate(_, false) if !self.is_calibrating() => Some(Why::NothingToStop),
            _ => None,
        }
    }

    /// Does what the owner wants, or says why not.
    pub fn wish(&mut self, now: Now, wish: Wish) -> Turn {
        let mut turn = self.pass(now);
        if let Some(why) = self.why(wish) {
            turn.says = Some(Word::Why(why));
            return turn;
        }
        if wish == Wish::Drop {
            self.drop_failure(&mut turn);
            return turn;
        }
        if let Some(want) = self.want_of(wish) {
            if wish == Wish::Again {
                self.trouble = None;
            }
            self.begin(want, &mut turn);
        }
        // The levels that were asked for lie elsewhere on the way ahead, or not on it.
        self.settle_draft();
        turn
    }

    /// Asks for something that can be asked for. What failed before of this kind is over.
    fn begin(&mut self, want: Want, turn: &mut Turn) {
        if self.failed(kind(&want)).is_some() {
            self.trouble = None;
        }
        let ask = self.ask(want);
        turn.asks.push(ask);
    }

    /// Leaves what has failed as it is.
    fn drop_failure(&mut self, turn: &mut Turn) {
        match self.failure() {
            Some(Failure::Asked(Trouble { want, unknown })) => {
                self.trouble = None;
                turn.says = Some(Word::Dropped(want, unknown));
            }
            Some(Failure::Stuck) => {
                // The mode that stayed is the owner's now, and the levels wait.
                if let Some(modes) = &self.modes {
                    let on = modes.on;
                    self.begin(Want::Mode(on), turn);
                }
            }
            None => {}
        }
    }

    /// Asks for what a page needs. Only the panel itself wants these.
    pub(crate) fn fetch(&mut self, want: Want, turn: &mut Turn) {
        if !self.is_busy(kind(&want)) {
            self.begin(want, turn);
        }
    }

    /// Begins, moves or ends the countdown as the daemon tells it.
    pub(crate) fn hear_count(&mut self, told: Option<u32>) {
        let Some(seconds) = told else {
            self.count = None;
            self.ended = false;
            return;
        };
        let end = self
            .now
            .ms
            .saturating_add((seconds as u64).saturating_mul(1000));
        match self.count {
            Some(count) => {
                // Only downwards, and not for the time a message takes.
                if seconds == 0 {
                    self.count = None;
                    self.ended = true;
                } else if end.saturating_add(1500) < count.end {
                    self.count = Some(Count {
                        end,
                        all: count.all,
                    });
                }
            }
            None => {
                if self.ended && seconds <= 3 {
                    return;
                }
                self.ended = false;
                let mut all = seconds;
                if let Some(reserve) = self.reserve() {
                    if reserve.warn > all {
                        all = reserve.warn;
                    }
                }
                if seconds > 0 {
                    self.count = Some(Count { end, all });
                } else {
                    self.ended = true;
                }
            }
        }
    }
}
