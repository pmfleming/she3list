//! What happens to the record when something is told, or when time passes.

use crate::charge::Zone;
use crate::clock::between;
use crate::draft::Draft;
use crate::idle::can_be;
use crate::levels::reserve_wrong;
use crate::model::{
    Errand, GONE_MS, Kind, Model, PACKS, Page, Row, SHOW_MS, Service, Trouble, kind,
};
use crate::seam::{
    Ask, Battery, Bend, Idle, News, Now, Outlook, Pack, Point, Reply, Reserve, Rest, Told, Want,
};
use crate::show::Word;
use crate::text::shorten;
use crate::thin::thinned;
use crate::used::{Sums, sums_of};
use crate::wish::tune_of;

/// No battery of a laptop takes or gives more, in milliwatts.
const FLOW: i64 = 1_000_000;
/// No forecast is longer: a thousand hours, in seconds.
const FORECAST: u32 = 3_600_000;
/// No countdown is longer, in seconds.
const COUNT: u32 = 3_600;

/// What follows from something that happened.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Turn {
    /// What is asked of the daemons.
    pub asks: Vec<Ask>,
    /// What there is to say.
    pub says: Option<Word>,
}

impl Turn {
    /// Nothing follows.
    pub fn nothing() -> Turn {
        Turn {
            asks: Vec::new(),
            says: None,
        }
    }
}

/// A flow that can be.
fn flow(told: Option<i64>) -> Option<i64> {
    match told {
        Some(flow) if flow <= FLOW && flow >= 0_i64.saturating_sub(FLOW) => Some(flow),
        _ => None,
    }
}

/// An amount that can be: more than nothing.
fn amount(told: Option<i64>) -> Option<i64> {
    match told {
        Some(energy) if energy > 0 => Some(energy),
        _ => None,
    }
}

/// Leaves out of a pack what cannot be.
fn believe_pack(pack: &mut Pack) {
    shorten(&mut pack.key);
    shorten(&mut pack.maker);
    shorten(&mut pack.serial);
    if let Some(energy) = pack.energy {
        if energy < 0 {
            pack.energy = None;
        }
    }
    pack.full = amount(pack.full);
    pack.new = amount(pack.new);
    if let Some(mut limits) = pack.limits {
        if limits.stop > 100 || limits.resume >= limits.stop {
            pack.limits = None;
        } else {
            if let Some((resume, stop)) = limits.holds {
                let same = resume == limits.resume && stop == limits.stop;
                if !limits.on || same || stop > 100 || resume >= stop {
                    limits.holds = None;
                }
            }
            pack.limits = Some(limits);
        }
    }
}

/// The way to the end, if it can be one: it goes on in time, and never back in charge. A
/// point that says no more than the one before it is left out, so there is one for each per
/// cent at most. One that cannot be on the way makes the whole of it a guess, and none is
/// taken then.
fn believe_way(battery: &Battery) -> Vec<Bend> {
    let mut way: Vec<Bend> = Vec::new();
    let Outlook::Ends { target, seconds } = battery.outlook else {
        return way;
    };
    let up = target > battery.percent;
    let mut last = Bend {
        seconds: 0,
        percent: battery.percent,
    };
    let mut i = 0;
    while i < battery.way.len() {
        if let Some(step) = battery.way.get(i) {
            let ahead = if up {
                step.percent >= last.percent && step.percent <= target
            } else {
                step.percent <= last.percent && step.percent >= target
            };
            if !ahead || step.seconds < last.seconds || step.seconds > seconds {
                return Vec::new();
            }
            let new = step.percent != last.percent;
            if new && step.seconds == last.seconds {
                return Vec::new();
            }
            last = *step;
            if new && last.percent != target {
                if last.seconds == seconds {
                    return Vec::new();
                }
                way.push(last);
            }
        }
        i = i.saturating_add(1);
    }
    way
}

/// Leaves out of a battery what cannot be.
fn believe(battery: &mut Battery, now: i64) {
    battery.percent = between(battery.percent, 0, 100);
    battery.flow = flow(battery.flow);
    battery.strongest = amount(flow(battery.strongest));
    if let Outlook::Ends { target, seconds } = battery.outlook {
        if target > 100 || seconds > FORECAST {
            battery.outlook = Outlook::Nothing;
        }
    }
    battery.way = believe_way(battery);
    if battery.read > now {
        battery.read = now;
    }
    let levels = &mut battery.levels;
    levels.low.at = between(levels.low.at, 0, 100);
    levels.critical.at = between(levels.critical.at, 0, levels.low.at);
    let mut i = 0;
    while i < battery.packs.len() {
        if let Some(pack) = battery.packs.get_mut(i) {
            believe_pack(pack);
        }
        i = i.saturating_add(1);
    }
}

/// Hibernating by itself, if a daemon can have set it so. It is asked for as a whole: with
/// one number that is not known none of it can be changed, and none is shown as known.
fn believe_reserve(told: Option<Reserve>) -> Option<Reserve> {
    match told {
        Some(reserve) if reserve_wrong(&reserve).is_none() => Some(reserve),
        _ => None,
    }
}

/// The idle times, if a daemon can have set them. They too are asked for as a whole.
fn believe_idle(told: Option<Idle>) -> Option<Idle> {
    match told {
        Some(idle) if can_be(&idle.battery) && can_be(&idle.plugged) => Some(idle),
        _ => None,
    }
}

/// The points of a history that can be, in their order.
fn believe_past(told: &[Point], now: i64) -> Vec<Point> {
    let mut points: Vec<Point> = Vec::new();
    let mut i = 0;
    while i < told.len() {
        if let Some(point) = told.get(i) {
            let fits = match points.last() {
                Some(last) => point.at > last.at && point.used >= last.used,
                None => true,
            };
            if fits && point.at <= now {
                points.push(Point {
                    at: point.at,
                    used: point.used,
                    percent: between(point.percent, 0, 100),
                    flow: flow(point.flow),
                    follows: point.follows,
                });
            }
        }
        i = i.saturating_add(1);
    }
    points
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
        self.now = Now {
            ms,
            utc: now.utc,
            offset: now.offset,
        };
        while let Some(place) = self.late() {
            if let Some(errand) = self.take_errand(place) {
                self.end_late(&errand, &mut turn);
            }
        }
        if let Some(count) = self.count {
            if self.now.ms >= count.end {
                self.count = None;
                self.ended = true;
                turn.says = Some(Word::TimeUp);
            }
        }
        self.look_at_sums(&mut turn);
        self.look_at_past(&mut turn);
        self.settle_draft();
        if let Some(gone) = self.gone {
            if self.now.ms >= gone {
                self.go_down(&mut turn);
            }
        }
        turn
    }

    /// The place of something that has waited long enough.
    fn late(&self) -> Option<usize> {
        let mut i = 0;
        while i < self.errands.len() {
            if let Some(errand) = self.errands.get(i) {
                if let Some(until) = errand.until {
                    if self.now.ms >= until {
                        return Some(i);
                    }
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Something was not answered, or no message shows that it was done.
    fn end_late(&mut self, errand: &Errand, turn: &mut Turn) {
        let want = errand.ask.want;
        match want {
            Want::Read => turn.says = Some(Word::NotRead),
            Want::Past => self.past_failed = Some(self.now.ms),
            Want::Used(period) => {
                self.used = Some((period, Sums::Failed));
                self.used_at = Some(self.now.ms);
            }
            Want::Limits(id, resume, stop) => {
                // It took the wish and keeps to something else.
                if errand.said {
                    if let Some(pack) = self.pack_of(id) {
                        if let Some(limits) = pack.limits {
                            if limits.resume == resume && limits.stop == stop {
                                if let Some((resume, stop)) = limits.holds {
                                    turn.says = Some(Word::Took(id, resume, stop));
                                    return;
                                }
                            }
                        }
                    }
                }
                self.fail(want, true, turn);
            }
            _ => self.fail(want, true, turn),
        }
    }

    /// Notes that something did not work.
    fn fail(&mut self, want: Want, unknown: bool, turn: &mut Turn) {
        self.trouble = Some(Trouble { want, unknown });
        turn.says = Some(Word::Failed(want, unknown));
    }

    /// Asks for the energy if somebody looks at it and it is not known or old.
    fn look_at_sums(&mut self, turn: &mut Turn) {
        if let Some(at) = self.sums_at() {
            if self.now.ms >= at {
                let period = self.period;
                self.fetch(Want::Used(period), turn);
            }
        }
    }

    /// The daemon has told something.
    pub fn hear(&mut self, now: Now, news: News) -> Turn {
        let mut turn = self.pass(now);
        match news {
            News::Told(told) => self.hear_told(told, &mut turn),
            News::Past { ask, points } => {
                if self.take_answer(ask, Kind::Past).is_some() {
                    self.past = Some(thinned(believe_past(&points, self.now.utc)));
                    self.past_failed = None;
                }
            }
            News::Used { ask, used } => {
                if let Some(errand) = self.take_answer(ask, Kind::Used) {
                    if let Want::Used(period) = errand.ask.want {
                        self.used = Some((period, sums_of(&used)));
                        self.used_at = Some(self.now.ms);
                        self.look_at_sums(&mut turn);
                    }
                }
            }
            News::Answer { ask, reply } => self.hear_answer(ask, reply, &mut turn),
            News::Down => {
                match self.service {
                    Service::Down => {}
                    // There is nothing to keep.
                    Service::New => self.go_down(&mut turn),
                    Service::Well => self.go_away(&mut turn),
                }
            }
        }
        // Whatever it was, what is in the hand may be gone with it.
        self.settle_draft();
        turn
    }

    /// The daemon went away. What it told stays for a moment. What was only read is read
    /// again when it is back; of the rest its next message shows whether it was done.
    fn go_away(&mut self, turn: &mut Turn) {
        turn.asks = Vec::new();
        if self.gone.is_some() {
            return;
        }
        self.gone = Some(self.now.ms.saturating_add(GONE_MS));
        self.past_of = None;
        let shown = self.now.ms.saturating_add(SHOW_MS);
        let mut left: Vec<Errand> = Vec::new();
        let mut i = 0;
        while i < self.errands.len() {
            if let Some(errand) = self.errands.get(i) {
                match errand.ask.want {
                    Want::Read | Want::Past | Want::Used(_) => {}
                    want => left.push(Errand {
                        ask: errand.ask,
                        said: errand.said || kind(&want) != Kind::Rest,
                        until: Some(match errand.until {
                            Some(until) if until < shown => until,
                            _ => shown,
                        }),
                    }),
                }
            }
            i = i.saturating_add(1);
        }
        self.errands = left;
    }

    /// The daemon does not answer.
    fn go_down(&mut self, turn: &mut Turn) {
        self.service = Service::Down;
        self.gone = None;
        self.errands = Vec::new();
        self.trouble = None;
        self.count = None;
        self.ended = false;
        self.draft = None;
        self.past_of = None;
        turn.asks = Vec::new();
        turn.says = Some(Word::Gone);
    }

    /// Takes the request with this number out of the list, if it still waits and was one of
    /// this kind. What answers something else is no answer.
    fn take_answer(&mut self, ask: u32, of: Kind) -> Option<Errand> {
        match (self.place_of(ask), self.errand(of)) {
            (Some(place), Some(errand)) if errand.ask.number == ask => self.take_errand(place),
            _ => None,
        }
    }

    fn place_of(&self, ask: u32) -> Option<usize> {
        let mut i = 0;
        while i < self.errands.len() {
            if let Some(errand) = self.errands.get(i) {
                if errand.ask.number == ask {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Everything is told anew.
    fn hear_told(&mut self, told: Told, turn: &mut Turn) {
        if self.is_down() {
            turn.says = Some(Word::Back);
        }
        let new = self.service == Service::New;
        self.service = Service::Well;
        self.gone = None;
        let was = self.level();
        let mut battery = told.battery;
        self.unshown = 0;
        if let Some(battery) = &mut battery {
            self.unshown = battery.packs.len().saturating_sub(PACKS);
            battery.packs.truncate(PACKS);
            believe(battery, self.now.utc);
        }
        self.battery = battery;
        let mut modes = told.modes;
        if let Some(modes) = &mut modes {
            if let Some(held) = &mut modes.held {
                shorten(&mut held.app);
            }
        }
        self.modes = modes;
        let counts = told.sleep.counts;
        let mut sleep = told.sleep;
        if let Some(block) = &mut sleep.block {
            shorten(&mut block.app);
            shorten(&mut block.why);
        }
        sleep.reserve = believe_reserve(sleep.reserve);
        self.sleep = Some(sleep);
        self.idle = believe_idle(told.idle);
        self.acts = told.dozes;
        self.settle();
        let counted = self.count.is_some();
        self.hear_count(match counts {
            Some(seconds) => Some(between(seconds, 0, COUNT)),
            None => None,
        });
        if !new && turn.says.is_none() {
            let is = self.level();
            if self.count.is_some() && !counted {
                turn.says = Some(Word::Counts);
            } else if is == Zone::Critical && was != is || is == Zone::Low && was == Zone::Normal {
                turn.says = Some(Word::Reached(is));
            }
        }
        self.look_at_errands(turn);
        let mut healed = false;
        if let Some(trouble) = &self.trouble {
            healed = self.is_shown_done(&trouble.want);
        }
        if healed {
            self.trouble = None;
        }
        if let Some(battery) = &self.battery {
            let newest = battery.newest;
            if self.past_of != Some(newest) && !self.is_busy(Kind::Past) {
                self.past_of = Some(newest);
                self.fetch(Want::Past, turn);
            }
        }
        self.look_at_past(turn);
        self.look_at_sums(turn);
    }

    /// The pack and the row that are shown exist.
    fn settle(&mut self) {
        if let Some(battery) = &self.battery {
            if self.this().is_none() {
                if let Some(pack) = battery.packs.first() {
                    self.pack = pack.id;
                    // A limit in the hand was one of the pack that is gone.
                    if let Some(Draft::Limits(_)) = &self.draft {
                        self.draft = None;
                    }
                }
            }
        } else {
            match self.row {
                Row::Rest(_) => {}
                _ => self.row = Row::Rest(Rest::Lock),
            }
            self.page = Page::First;
        }
    }

    /// Something that was asked has an answer.
    fn hear_answer(&mut self, ask: u32, reply: Reply, turn: &mut Turn) {
        let Some(place) = self.place_of(ask) else {
            return;
        };
        let Some(errand) = self.errands.get(place) else {
            return;
        };
        if errand.said {
            // It has been answered already. A second answer says nothing new, and would make
            // the wait for the daemon's message begin again.
            return;
        }
        let want = errand.ask.want;
        // No message tells what became of these.
        let ends = match want {
            Want::Read | Want::Past | Want::Used(_) | Want::Rest(_) => true,
            _ => false,
        };
        if reply == Reply::Done && !ends {
            let until = self.now.ms.saturating_add(SHOW_MS);
            if let Some(errand) = self.errands.get_mut(place) {
                errand.said = true;
                errand.until = Some(until);
            }
            self.look_at_errands(turn);
            return;
        }
        if let (Want::Rest(rest), Reply::Done, Some(sleep)) = (want, reply, &self.sleep) {
            if sleep.doing == Some(rest) {
                // It is done when a message shows that the daemon is not at it any more.
                if let Some(errand) = self.errands.get_mut(place) {
                    errand.said = true;
                    errand.until = None;
                }
                return;
            }
        }
        self.take_errand(place);
        match (want, reply) {
            (Want::Read, Reply::Done) => {
                turn.says = Some(Word::Read);
                self.used_at = None;
                self.look_at_sums(turn);
                let lacks = self.past.is_none() || self.past_failed.is_some();
                if self.service == Service::Well && lacks && self.battery.is_some() {
                    self.fetch(Want::Past, turn);
                }
            }
            (Want::Read, _) => turn.says = Some(Word::NotRead),
            (Want::Past, _) => self.past_failed = Some(self.now.ms),
            (Want::Used(period), _) => {
                self.used = Some((period, Sums::Failed));
                self.used_at = Some(self.now.ms);
                // Perhaps another period is shown by now.
                self.look_at_sums(turn);
            }
            (_, Reply::Done) => turn.says = Some(Word::Done(want)),
            (_, Reply::Refused) => self.fail(want, false, turn),
            (_, Reply::Unknown) => self.fail(want, true, turn),
        }
    }

    /// Does a message show this as done?
    pub(crate) fn is_shown_done(&self, want: &Want) -> bool {
        match want {
            Want::Protect(id, on) => match self.pack_of(*id) {
                Some(pack) => match pack.limits {
                    Some(limits) => limits.on == *on,
                    None => false,
                },
                None => false,
            },
            Want::Limits(id, resume, stop) => match self.pack_of(*id) {
                Some(pack) => match pack.limits {
                    Some(limits) => {
                        limits.resume == *resume
                            && limits.stop == *stop
                            && (limits.holds.is_none() || !limits.on)
                    }
                    None => false,
                },
                None => false,
            },
            Want::Once(id) => match self.pack_of(*id) {
                Some(pack) => pack.once,
                None => false,
            },
            Want::Pause(id, on) => match self.pack_of(*id) {
                Some(pack) => pack.paused == *on,
                None => false,
            },
            Want::Calibrate(id, on) => match self.pack_of(*id) {
                Some(pack) => pack.calibrates.is_some() == *on,
                None => false,
            },
            Want::Mode(mode) => match &self.modes {
                Some(modes) => modes.on == *mode && !modes.stuck,
                None => false,
            },
            Want::Follow => match &self.modes {
                Some(modes) => {
                    modes.follows && !modes.stuck && self.mode_wanted() == Some(modes.on)
                }
                None => false,
            },
            Want::Tune(tune, on) => match &self.modes {
                Some(modes) => tune_of(&modes.tunes, *tune) == Some(*on),
                None => false,
            },
            Want::Levels(levels) => match &self.battery {
                Some(battery) => battery.levels == *levels,
                None => false,
            },
            Want::Reserve(reserve) => match &self.sleep {
                Some(sleep) => sleep.reserve == Some(*reserve),
                None => false,
            },
            Want::Idle(idle) => self.idle == Some(*idle),
            Want::Awake(on) => match &self.sleep {
                Some(sleep) => sleep.awake == *on,
                None => false,
            },
            Want::Spare => match &self.sleep {
                Some(sleep) => sleep.counts.is_none(),
                None => false,
            },
            Want::Rest(_) | Want::Read | Want::Past | Want::Used(_) => false,
        }
    }

    /// Ends what a message shows as done. What the daemon was at and is not any more may as
    /// well have been refused, by itself or by a question for a password: its answer says
    /// so, and has a moment to come.
    fn look_at_errands(&mut self, turn: &mut Turn) {
        let mut doing = None;
        if let Some(sleep) = &self.sleep {
            doing = sleep.doing;
        }
        let mut i = 0;
        while i < self.errands.len() {
            let mut done = false;
            // What is new about the end of the wait.
            let mut until = None;
            if let Some(errand) = self.errands.get(i) {
                match errand.ask.want {
                    Want::Rest(rest) => {
                        if doing == Some(rest) {
                            until = Some(None);
                        } else if errand.said {
                            // Also when the daemon was away meanwhile, which ends the wait.
                            done = true;
                        } else if errand.until.is_none() {
                            until = Some(Some(self.now.ms.saturating_add(SHOW_MS)));
                        }
                    }
                    want => done = self.is_shown_done(&want),
                }
            }
            if done {
                if let Some(errand) = self.take_errand(i) {
                    turn.says = Some(Word::Done(errand.ask.want));
                }
            } else {
                if let (Some(until), Some(errand)) = (until, self.errands.get_mut(i)) {
                    errand.until = until;
                }
                i = i.saturating_add(1);
            }
        }
    }

    /// The panel opens: the row it opens with, and the first tab.
    pub fn open(&mut self, now: Now) -> Turn {
        self.open = true;
        self.draft = None;
        self.page = Page::First;
        self.row = if self.battery.is_none() && self.service != Service::New {
            Row::Rest(Rest::Lock)
        } else {
            Row::Battery
        };
        self.pass(now)
    }

    /// The panel closes. What is under way goes on.
    pub fn shut(&mut self) {
        self.open = false;
        self.draft = None;
    }

    /// Another row, or another tab of its page. A row that is not there is not chosen, and
    /// for a tab that the row does not have now its first one is opened.
    pub fn turn_to(&mut self, now: Now, row: Row, page: Page) -> Turn {
        let was = (self.row, self.page);
        if self.has_row(row) {
            self.row = row;
        }
        self.page = if self.has_page(page) {
            page
        } else {
            Page::First
        };
        if was.0 != self.row || was.1 != self.page {
            self.draft = None;
        }
        self.pass(now)
    }

    /// The limits of this pack are shown.
    pub fn show_pack(&mut self, id: crate::seam::PackId) {
        if self.pack_of(id).is_some() && self.pack != id {
            self.pack = id;
            self.draft = None;
        }
    }
}
