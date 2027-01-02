//! What the core tells, in words.

use battery_core::charge::{Ahead, Doing, Guard, Mile, Zone, minutes};
use battery_core::clock::{MINUTE, day_of, local, minute_of, weekday};
use battery_core::draft::{Draft, IdleDraft};
use battery_core::idle::{Hand, stands, total};
use battery_core::levels::{Line, Rule, Wrong};
use battery_core::model::{Model, Page, Row};
use battery_core::news::Turn;
use battery_core::past::Spot;
use battery_core::seam::{
    Battery, Can, Cause, Does, Idle, Lid, Mode, Outlook, Pack, PackId, Period, Phase, Rest, Sure,
    Tune, Want,
};
use battery_core::show::{BatteryEnd, Bottom, ByCharge, ModeEnd, RestEnd, Why, Wish, Word, health};
use battery_core::used::{Line as Usage, Sums, Who, percent_of};
use frame::text::folded;
use frame::words::Words;
use kit::because;
use kit::reason::{Because, Name, Reason};
use kit_core::core::say::Tone;
use kit_core::desk::words::string;

const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// What closing the lid can do, in the order of its options.
pub const LIDS: [(Lid, &str); 6] = [
    (Lid::System, "System default"),
    (Lid::Nothing, "Nothing"),
    (Lid::Lock, "Lock"),
    (Lid::Suspend, "Suspend"),
    (Lid::Hibernate, "Hibernate"),
    (Lid::Both, "Suspend + hibernate"),
];

/// The modes in their order, with their names.
pub const MODES: [(Mode, &str); 3] = [
    (Mode::Saver, "Saver"),
    (Mode::Balanced, "Balanced"),
    (Mode::Performance, "Performance"),
];

/// A time of day, from the minute of the day.
pub fn hour(minute: u32) -> String {
    format!("{:02}:{:02}", minute / 60 % 24, minute % 60)
}

/// An amount in thousandths, with so many digits after the point, rounded.
fn thousandths(amount: i64, digits: usize) -> String {
    format!("{:.digits$}", amount as f64 / 1000.)
}

/// The panel's words and its record, which is all a sentence needs.
#[derive(Clone, Copy)]
pub struct Voice<'a> {
    pub words: &'a Words,
    pub model: &'a Model,
    /// How high a page is.
    pub high: f32,
}

impl Voice<'_> {
    pub fn say(&self, text: &str) -> String {
        self.words.say(text)
    }

    pub fn fill(&self, sentence: &str, parts: &[&str]) -> String {
        self.words.fill(sentence, parts)
    }

    fn because(&self, because: Because) -> Reason {
        self.words.because(because, [])
    }

    fn because_of<const NAMES: usize>(
        &self,
        because: Because<NAMES>,
        names: [&dyn Name; NAMES],
    ) -> Reason {
        self.words.because(because, names)
    }

    /// Two sentences on one line. An empty one is left out.
    fn both(&self, first: String, second: String) -> String {
        match (first.is_empty(), second.is_empty()) {
            (true, _) => second,
            (_, true) => first,
            _ => format!("{first} · {second}"),
        }
    }

    // ---- Times ----

    /// "42 min", "1 h 05 min", "2 h": how long something takes, in milliseconds.
    pub fn long(&self, ms: i64) -> String {
        let all = minutes(ms);
        let (hours, left) = (all / 60, all % 60);
        match (hours, left) {
            (0, _) => self.fill("{} min", &[&left.to_string()]),
            (_, 0) => self.fill("{} h", &[&hours.to_string()]),
            _ => self.fill("{} h {} min", &[&hours.to_string(), &format!("{left:02}")]),
        }
    }

    /// An idle time in minutes: "Never", "30 min", "1 h 30 min", "2 d".
    pub fn after(&self, minutes: i64) -> String {
        let (days, hours, left) = (minutes / 1440, minutes / 60, minutes % 60);
        match minutes {
            ..=0 => self.say("Never"),
            1..60 => self.fill("{} min", &[&minutes.to_string()]),
            _ if minutes % 1440 == 0 => self.fill("{} d", &[&days.to_string()]),
            _ if left == 0 => self.fill("{} h", &[&hours.to_string()]),
            _ => self.fill("{} h {} min", &[&hours.to_string(), &left.to_string()]),
        }
    }

    /// The same at a handle, where there is little room: "1:30 h".
    pub fn briefly(&self, minutes: i64) -> String {
        if minutes > 60 && minutes % 60 != 0 {
            let time = format!("{}:{:02}", minutes / 60, minutes % 60);
            return self.fill("{} h", &[&time]);
        }
        self.after(minutes)
    }

    /// The time on the clock on the wall.
    pub fn clock(&self, at: i64) -> String {
        hour(minute_of(local(at, self.model.now.offset)))
    }

    /// The day of a moment, unless it is today.
    pub fn day(&self, at: i64) -> String {
        if self.model.days_ago(at) == 0 {
            String::new()
        } else {
            self.weekday(at)
        }
    }

    /// Its first three letters.
    pub fn weekday(&self, at: i64) -> String {
        let day = weekday(day_of(local(at, self.model.now.offset)));
        self.say(DAYS[day as usize % 7])
    }

    /// "18:32", or "Wed 18:32" on another day.
    pub fn when(&self, at: i64) -> String {
        let (day, time) = (self.day(at), self.clock(at));
        if day.is_empty() {
            time
        } else {
            format!("{day} {time}")
        }
    }

    fn until(&self, at: i64) -> String {
        self.long(at.saturating_sub(self.model.now.utc))
    }

    // ---- Amounts ----

    /// "12.4 W out"
    pub fn flow(&self, flow: Option<i64>) -> String {
        let Some(flow) = flow else {
            return self.say("Watts not known");
        };
        let watts = thousandths(flow.abs(), 1);
        let watts = watts.strip_suffix(".0").unwrap_or(&watts);
        match flow {
            _ if flow.abs() < battery_core::charge::STILL => self.say("0 W"),
            1.. => self.fill("{} W in", &[watts]),
            _ => self.fill("{} W out", &[watts]),
        }
    }

    /// "46.1", in watt-hours.
    pub fn energy(&self, energy: Option<i64>) -> String {
        energy.map_or_else(|| "–".into(), |it| thousandths(it, 1))
    }

    /// "46.12"
    pub fn finely(&self, energy: i64) -> String {
        thousandths(energy, 2)
    }

    /// "12%", or "< 1%".
    fn part(&self, part: i64, whole: i64) -> String {
        match percent_of(part, whole) {
            0 => "< 1%".into(),
            share => format!("{share}%"),
        }
    }

    // ---- Names ----

    pub fn mode(&self, mode: Mode) -> String {
        let named = MODES.iter().find(|(it, _)| *it == mode);
        self.say(named.map_or("", |(_, name)| name))
    }

    pub fn row(&self, row: Row) -> String {
        match row {
            Row::Battery => self.say("Battery"),
            Row::Mode(mode) => self.mode(mode),
            Row::Rest(rest) => self.rest(rest),
        }
    }

    pub fn rest(&self, rest: Rest) -> String {
        self.say(match rest {
            Rest::Lock => "Lock",
            Rest::Suspend => "Suspend",
            Rest::Hibernate => "Hibernate",
        })
    }

    pub fn tune(&self, tune: Tune) -> String {
        self.say(match tune {
            Tune::Adaptive => "Adaptive tuning",
            Tune::Trickle => "Trickle charge",
            Tune::Screen => "Screen saving",
            Tune::Graphics => "Graphics saving",
        })
    }

    /// The name of the shown pack, if there are several.
    pub fn pack(&self) -> String {
        self.name_of(self.model.pack)
    }

    /// The name of any pack, if there are several.
    fn name_of(&self, id: PackId) -> String {
        match self.model.pack_of(id) {
            Some(pack) if self.model.has_several() => string(&pack.key),
            _ => String::new(),
        }
    }

    /// A sentence about the shown pack: with its name, or else without.
    fn of_pack(&self, one: &str, several: &str, parts: &[&str]) -> String {
        self.of(self.model.pack, one, several, parts)
    }

    /// The same about any pack.
    fn of(&self, id: PackId, one: &str, several: &str, parts: &[&str]) -> String {
        let pack = self.name_of(id);
        if pack.is_empty() {
            return self.fill(one, parts);
        }
        let mut all = vec![pack.as_str()];
        all.extend(parts);
        self.fill(several, &all)
    }

    /// The name of a button that is about the shown pack.
    pub fn about_pack(&self, one: &str, several: &str) -> String {
        self.of_pack(one, several, &[])
    }

    /// What Alt B does.
    pub fn protects(&self) -> String {
        if self.model.is_protected() {
            self.about_pack("Charge it without limits", "Charge {} without limits")
        } else {
            self.about_pack("Protect the battery", "Protect {}")
        }
    }

    /// What the large button does on a row.
    pub fn does_go(&self, row: Row) -> String {
        match row {
            Row::Battery => self.protects(),
            Row::Mode(mode) => self.fill("Use {}", &[&self.mode(mode)]),
            Row::Rest(Rest::Lock) => self.say("Lock now"),
            Row::Rest(Rest::Suspend) => self.say("Suspend now"),
            Row::Rest(Rest::Hibernate) => self.say("Hibernate now"),
        }
    }

    /// The same in one word, for Enter.
    pub fn enter(&self, row: Row) -> String {
        match row {
            Row::Battery if self.model.is_protected() => self.say("Unprotect"),
            Row::Battery => self.say("Protect"),
            Row::Mode(_) => self.say("Use"),
            Row::Rest(rest) => self.rest(rest),
        }
    }

    /// Who holds the mode.
    pub fn holder(&self) -> String {
        let hold = self.model.modes.as_ref().and_then(|it| it.held.as_ref());
        hold.map_or_else(String::new, |it| string(&it.app))
    }

    /// Who blocks sleep, and why: an application, or the owner.
    pub fn blocker(&self) -> Option<(String, String)> {
        match self.model.blocks(Rest::Suspend)? {
            Why::Awake => Some((self.say("Keep awake"), self.say("Alt W ends it"))),
            _ => {
                let sleep = self.model.sleep.as_ref()?;
                let block = sleep.block.as_ref()?;
                Some((string(&block.app), string(&block.why)))
            }
        }
    }

    /// Why it does not sleep.
    fn blocks(&self) -> Reason {
        if self.model.blocks(Rest::Suspend) == Some(Why::Awake) {
            return self.because(because!("Keep awake is on · Alt W ends it"));
        }
        let app = self.blocker().unwrap_or_default().0;
        match app.trim().is_empty() {
            true => self.because(because!("An application blocks it")),
            false => self.because_of(because!("{} blocks it"), [&app]),
        }
    }

    /// The same for the line at rest, with what the application says of it, if that is short.
    fn blocks_at_rest(&self) -> String {
        let blocks = self.blocks().text().to_string();
        if self.model.blocks(Rest::Suspend) == Some(Why::Awake) {
            return blocks;
        }
        let (app, why) = self.blocker().unwrap_or_default();
        if app.chars().count() + why.chars().count() > 30 || why.is_empty() {
            return blocks;
        }
        format!("{blocks} · {}", small(&why))
    }

    fn cause(&self, cause: Cause) -> String {
        self.say(match cause {
            Cause::Hot => "too hot",
            Cause::Lap => "on your lap",
            Cause::Other => "by the computer",
        })
    }

    /// "70 to 80%"
    fn between(&self, (resume, stop): (u32, u32)) -> String {
        self.fill("{} to {}%", &[&resume.to_string(), &stop.to_string()])
    }

    /// "70–80%"
    pub fn range((resume, stop): (u32, u32)) -> String {
        format!("{resume}–{stop}%")
    }

    fn limits_of(&self, id: PackId) -> (u32, u32) {
        let limits = self.model.limits_of(id);
        limits.map_or((0, 100), |it| (it.resume, it.stop))
    }

    // ---- The battery ----

    /// What it does.
    pub fn doing(&self) -> String {
        self.say(match self.model.doing() {
            Doing::None => "No battery",
            Doing::Calibrating => "Calibrating",
            Doing::Draining => "Plugged in, draining",
            Doing::Once => "Charging to 100%",
            Doing::OnBattery => "On battery",
            Doing::Paused => "Paused by you",
            Doing::Charging => "Charging",
            Doing::Full => "Full",
            Doing::Stopped(at) => return self.fill("Paused at {}%", &[&at.to_string()]),
            Doing::Between => "Plugged in, not charging",
            Doing::Waiting => "Waiting to charge",
        })
    }

    /// "9 min ago"
    pub fn ago(&self, ms: i64) -> String {
        self.fill("{} ago", &[&self.long(ms)])
    }

    /// What stands under the name of the battery.
    pub fn battery_now(&self) -> String {
        let model = self.model;
        let more = if model.is_estimating() {
            self.say("estimating")
        } else if model.is_old() {
            self.ago(model.age())
        } else {
            let left = model.left().filter(|_| !model.is_calibrating());
            left.map_or_else(String::new, |left| format!("≈ {}", self.long(left)))
        };
        self.both(self.doing(), more)
    }

    /// The right end of its row, before the charge, and whether it is amber.
    pub fn battery_end(&self) -> (String, bool) {
        match self.model.battery_end() {
            BatteryEnd::Setting => (self.say("Setting"), false),
            BatteryEnd::Calibrating => (self.say("Calibrating"), false),
            BatteryEnd::Paused => (self.say("Paused"), true),
            BatteryEnd::Once => (self.say("To 100%"), false),
            BatteryEnd::Holds(resume, stop) => {
                let now = self.fill("{} now", &[&Self::range((resume, stop))]);
                (now, true)
            }
            BatteryEnd::Old(age) => (self.ago(age), true),
            BatteryEnd::Left(left) => (self.long(left), false),
            BatteryEnd::Estimating => (self.say("Estimating"), false),
            BatteryEnd::Empty => (String::new(), false),
        }
    }

    pub fn mode_end(&self, mode: Mode) -> String {
        match self.model.mode_end(mode) {
            ModeEnd::NotAvailable => self.say("Not available"),
            ModeEnd::Asked => self.say("Asked"),
            ModeEnd::Limited(_) => self.say("Limited"),
            ModeEnd::Held => self.say("Held"),
            ModeEnd::InUse => self.say("In use"),
            ModeEnd::ComesAt(at) => self.fill("at {}%", &[&at.to_string()]),
            ModeEnd::Empty => String::new(),
        }
    }

    pub fn rest_end(&self, rest: Rest) -> String {
        match self.model.rest_end(rest) {
            RestEnd::Counts(seconds) => self.fill("in {} s", &[&seconds.to_string()]),
            RestEnd::Asked => self.say("Asked"),
            RestEnd::NotKnown => self.say("Not known"),
            RestEnd::NotPossible => self.say("Not possible"),
            RestEnd::Blocked => self.say("Blocked"),
            RestEnd::Empty => String::new(),
        }
    }

    /// What stands under the name of a mode.
    pub fn mode_now(&self, mode: Mode) -> String {
        match self.model.mode_end(mode) {
            ModeEnd::NotAvailable => self.say("Not available"),
            ModeEnd::Asked => self.say("Asked for"),
            ModeEnd::Limited(cause) => self.both(self.say("In use"), self.cause(cause)),
            ModeEnd::Held => self.fill("Held by {}", &[&self.holder()]),
            ModeEnd::InUse => self.say("In use"),
            _ => self.say("Not in use"),
        }
    }

    /// What stands under the name of a way of sleeping.
    pub fn rest_now(&self, rest: Rest) -> String {
        let model = self.model;
        let by_itself = model.dozes();
        let app = || self.blocker().unwrap_or_default().0;
        let end = model.rest_end(rest);
        match end {
            RestEnd::Counts(_) if model.blocks(rest).is_some() => {
                return self.fill("Blocked by {}", &[&app()]);
            }
            RestEnd::Counts(seconds) => {
                return self.fill("Hibernating in {} s", &[&seconds.to_string()]);
            }
            RestEnd::Asked => return self.say("Asked for"),
            RestEnd::NotKnown => return self.say("Not known if it worked"),
            RestEnd::Blocked if by_itself => return self.fill("Blocked by {}", &[&app()]),
            RestEnd::Blocked => {
                let blocked = self.fill("blocked by {}", &[&app()]);
                return self.both(self.say("No automatic sleep"), blocked);
            }
            _ => {}
        }
        let now = match end {
            RestEnd::NotPossible => self.cannot(rest).text().to_string(),
            _ if model.can(rest) == Can::Asks => return self.say("Asks for your password"),
            _ => self.say("Ready"),
        };
        if by_itself {
            now
        } else {
            self.both(now, self.say("no automatic sleep"))
        }
    }

    pub fn cannot(&self, rest: Rest) -> Reason {
        self.because(match rest {
            Rest::Suspend => because!("This computer cannot suspend"),
            _ => because!("This computer cannot hibernate"),
        })
    }

    // ---- Why not ----

    pub fn why(&self, why: Why) -> Reason {
        self.because(match why {
            Why::Down => because!("The service does not answer"),
            Why::Away => because!("The service is away · try again"),
            Why::NothingYet => because!("Nothing is known yet"),
            Why::NoBattery => because!("No battery here"),
            Why::NoLimits => because!("This battery has no limits"),
            Why::Busy => because!("The battery is still busy"),
            Why::Calibrating => because!("Calibrating: Alt C stops it"),
            Why::OncePaused => because!("Full charge waits: Alt P goes on"),
            Why::OnceAlready => because!("Charging to 100% already"),
            Why::PlugFirst => because!("Plug in first"),
            Why::NoLimitOn => because!("No limit is on: it charges full"),
            Why::NoPause => because!("Charging cannot be paused here"),
            Why::NoCalibrate => because!("This battery cannot be calibrated"),
            Why::NoModes => because!("Power modes are not available"),
            Why::Held => {
                let holder = self.holder();
                return match holder.trim().is_empty() {
                    true => self.because(because!("An application holds the mode")),
                    false => self.because_of(because!("{} holds the mode"), [&holder]),
                };
            }
            Why::Switching(mode) => {
                return self.because_of(because!("Switching to {}"), [&self.mode(mode)]);
            }
            Why::LevelsOn => because!("Levels are on"),
            Why::InUse => because!("In use already"),
            Why::NoTune => because!("This computer does not have it"),
            Why::NoIdle => because!("Automatic sleep is not available"),
            Why::NoNumber(wrong) => match wrong {
                Wrong::Stop => because!("Stop takes 1 to 100%"),
                Wrong::Resume => because!("Resume has to be below stop"),
                Wrong::Critical => because!("Critical cannot be above low"),
                Wrong::Low => because!("Low takes at most 100%"),
                Wrong::Reserve => because!("Hibernating takes 1 to 20%"),
                Wrong::Warning => because!("The warning takes 30 to 300 seconds"),
                Wrong::Times => because!("Sleep cannot wait longer than 7 days"),
            },
            Why::NotKnown => because!("Not known how it is set"),
            Why::Unanswered => because!("No answer yet · retry or drop"),
            Why::Resting(rest) => {
                let doing = self.because(match rest {
                    Rest::Lock => because!("Locking"),
                    Rest::Suspend => because!("Suspending"),
                    Rest::Hibernate => because!("Hibernating"),
                });
                return self.words.within(doing, because!("One moment: {}"));
            }
            Why::Cannot(rest) => return self.cannot(rest),
            Why::Blocked | Why::Awake => return self.blocks(),
            Why::NothingToStop => because!("Nothing to stop"),
            Why::NothingFailed => because!("Nothing has failed"),
            Why::Reading => because!("Reading already"),
            Why::Saving => because!("Still saving"),
        })
    }

    /// Why what is in the hand cannot be saved.
    pub fn rule(&self, rule: Rule) -> String {
        let number = |sentence, at: u32| self.fill(sentence, &[&at.to_string()]);
        match rule {
            Rule::NeedsNumber => self.say("A number is needed"),
            Rule::Stop => self.say("Stop takes 1 to 100%"),
            Rule::ResumeBelow => self.say("Resume stays below stop"),
            Rule::Takes(low, high) => {
                self.fill("Takes {} to {}%", &[&low.to_string(), &high.to_string()])
            }
            Rule::CriticalAt(at) => number("Critical is at {}%", at),
            Rule::LowAt(at) => number("Low is at {}%", at),
            Rule::SevenDays => self.say("At most 7 days"),
            Rule::Order => self.say("Suspend comes before hibernate"),
            Rule::Cannot => self.cannot(Rest::Hibernate).text().to_string(),
        }
    }

    // ---- What is under way ----

    /// The battery takes this.
    fn setting(&self, want: Want) -> String {
        match want {
            Want::Protect(id, true) => {
                let to = self.between(self.limits_of(id));
                self.of(id, "Setting {}", "Setting {} to {}", &[&to])
            }
            Want::Protect(id, _) => self.of(
                id,
                "Taking the limits off",
                "Taking the limits off: {}",
                &[],
            ),
            Want::Limits(id, resume, stop) => {
                let to = self.between((resume, stop));
                let now = self.model.holds_of(id).map(|holds| self.between(holds));
                match now {
                    Some(now) => self.of(
                        id,
                        "Setting {} · {} now",
                        "{}: setting {} · {} now",
                        &[&to, &now],
                    ),
                    None => self.of(id, "Setting {}", "{}: setting {}", &[&to]),
                }
            }
            Want::Once(_) => self.say("Asking for 100% once"),
            Want::Pause(id, true) => {
                self.of(id, "Pausing the charging", "Pausing the charging: {}", &[])
            }
            Want::Pause(id, _) => self.of(id, "Letting it charge", "Letting it charge: {}", &[]),
            Want::Calibrate(_, true) => self.say("Starting the calibration"),
            _ => self.say("Stopping the calibration"),
        }
    }

    fn saving(&self, want: Want) -> String {
        self.say(match want {
            Want::Idle(_) => "Saving the sleep times",
            Want::Levels(_) => "Saving the levels",
            Want::Reserve(_) => "Saving the level",
            Want::Awake(true) => "Asking to stay awake",
            Want::Awake(false) => "Letting it sleep again",
            Want::Spare => "Cancelling",
            _ => "Saving",
        })
    }

    /// The two idle times that stay when these are not saved: "30 min and 1 h". Those of the
    /// line that was changed, or else those that count now.
    fn times(&self, not: &Idle) -> String {
        let span = match self.model.times() {
            Some(it) if it.battery != not.battery => Some(it.battery),
            Some(it) if it.plugged != not.plugged => Some(it.plugged),
            _ => self.model.times_now(),
        };
        let span = span.map(|span| battery_core::idle::pair(&span));
        let (first, second) = span.map_or((0, 0), |it| (it.suspend, total(it)));
        self.fill("{} and {}", &[&self.after(first), &self.after(second)])
    }

    /// What was not done, and what holds instead.
    fn not_done(&self, want: Want) -> String {
        match want {
            Want::Limits(id, ..) => {
                let keeps = self.model.keeps_of(id).unwrap_or((0, 100));
                let still = self.fill("still {}", &[&self.between(keeps)]);
                self.both(self.say("Not set"), still)
            }
            Want::Idle(idle) => {
                let still = self.fill("still {}", &[&self.times(&idle)]);
                self.both(self.say("Not saved"), still)
            }
            Want::Mode(mode) => {
                let on = self.model.mode_on().map(|it| self.mode(it));
                let stays = on.map_or_else(String::new, |it| self.fill("{} stays", &[&it]));
                self.both(self.fill("{} not set", &[&self.mode(mode)]), stays)
            }
            Want::Rest(rest) => self.fill("{} was refused", &[&self.rest(rest)]),
            want => self.fill("{} was refused", &[&self.thing(want)]),
        }
    }

    /// What was asked for, as a thing.
    fn thing(&self, want: Want) -> String {
        self.say(match want {
            Want::Protect(..) | Want::Limits(..) => "The limits",
            Want::Once(_) => "Charging to 100%",
            Want::Pause(_, true) => "Pausing",
            Want::Pause(..) => "Charging",
            Want::Calibrate(..) => "Calibrating",
            Want::Mode(mode) => return self.mode(mode),
            Want::Follow => "Switching by level",
            Want::Tune(tune, _) => return self.tune(tune),
            Want::Levels(_) => "The levels",
            Want::Reserve(_) => "Hibernating by itself",
            Want::Idle(_) => "The sleep times",
            Want::Rest(rest) => return self.rest(rest),
            Want::Awake(_) => "Keep awake",
            Want::Spare => "Cancelling",
            Want::Read | Want::Past | Want::Used(_) => "Reading",
        })
    }

    // ---- The line at the bottom ----

    /// The line at the bottom. `rest` is what it says while there is nothing else.
    pub fn bottom(&self, bottom: Bottom, rest: impl FnOnce() -> String) -> String {
        match bottom {
            Bottom::Down => self.say("The power service does not answer"),
            Bottom::New => self.say("Asking for the battery"),
            Bottom::Counts(left) if self.model.blocks(Rest::Hibernate).is_some() => {
                let app = self.blocker().unwrap_or_default().0;
                self.fill("{} s · {} blocks it", &[&left.to_string(), &app])
            }
            Bottom::Counts(left) => self.fill("Hibernating in {} s", &[&left.to_string()]),
            Bottom::Password => self.say("Waits for your password"),
            Bottom::Resting(Rest::Lock) => self.say("Locking"),
            Bottom::Resting(Rest::Suspend) => self.say("Locks, then suspends"),
            Bottom::Resting(Rest::Hibernate) => self.say("Locks, then hibernates"),
            Bottom::Setting(want) => self.setting(want),
            Bottom::Switching(mode) => self.fill("Switching to {}", &[&self.mode(mode)]),
            Bottom::Saving(want) => self.saving(want),
            Bottom::Unknown(want) => self.fill("{}: no answer", &[&self.thing(want)]),
            Bottom::Refused(want) => self.not_done(want),
            Bottom::Stuck(mode) => self.not_done(Want::Mode(mode)),
            Bottom::Calibrating(Phase::Draining) => self.say("Calibrating · draining to 1%"),
            Bottom::Calibrating(Phase::Charging) => self.say("Calibrating · charging full"),
            Bottom::Old(age) => self.old(age),
            Bottom::Rest => rest(),
        }
    }

    /// "Read 9 min ago · hibernating waits"
    fn old(&self, age: i64) -> String {
        let read = self.fill("Read {}", &[&self.ago(age)]);
        let more = match self.model.reserve_guard() {
            Guard::Cannot | Guard::Off | Guard::NotKnown => "F5 reads again",
            _ => "hibernating waits",
        };
        self.both(read, self.say(more))
    }

    /// The sentence about a row and its tab.
    pub fn at_rest(&self, row: Row, page: Page) -> String {
        match (page, row) {
            (Page::Levels, _) => self.levels_at_rest(),
            (Page::Used, _) => self.used_at_rest(),
            (Page::Health, _) => self.health_at_rest(),
            (Page::First, Row::Battery) => self.battery_at_rest(),
            (Page::First, Row::Mode(mode)) => self.mode_at_rest(mode),
            (Page::First, Row::Rest(rest)) => self.rest_at_rest(rest),
        }
    }

    fn battery_at_rest(&self) -> String {
        let model = self.model;
        let Some(battery) = &model.battery else {
            return self.say("No battery here");
        };
        if model.is_estimating() {
            return self.say("Just unplugged · still estimating");
        }
        let level = model.level();
        let follows = model.modes.as_ref().is_none_or(|it| it.follows);
        if level != Zone::Normal && follows {
            let which = self.say(match level {
                Zone::Critical => "Critical battery",
                _ => "Low battery",
            });
            let on = match model.mode_on() {
                Some(mode) => self.fill("{} is on", &[&self.mode(mode)]),
                None => self.say("no power modes"),
            };
            return self.both(which, on);
        }
        let flow = battery.flow.unwrap_or(0);
        if flow.abs() >= battery_core::charge::STILL {
            let end = match model.end() {
                Some((_, at)) if flow < 0 => self.fill("empty at {}", &[&self.when(at)]),
                Some((to, at)) => self.fill("{}% at {}", &[&to.to_string(), &self.when(at)]),
                None => String::new(),
            };
            return self.both(self.flow(battery.flow), end);
        }
        match model.doing() {
            Doing::Paused => self.say("Alt P charges again"),
            Doing::Full => self.say("Full · nothing to charge"),
            Doing::Stopped(_) | Doing::Between => {
                let resume = model.keeps().map_or(0, |it| it.0);
                self.fill("Charges again below {}%", &[&resume.to_string()])
            }
            Doing::OnBattery => self.flow(battery.flow),
            _ => self.say("Plugged in · not charging yet"),
        }
    }

    fn levels_at_rest(&self) -> String {
        let model = self.model;
        let Some(limits) = model.limits() else {
            return self.say("No charge limits on this battery");
        };
        if let Some(holds) = model.holds() {
            return self.fill("Battery took {}", &[&self.between(holds)]);
        }
        if model.this().is_some_and(|it| it.once) {
            return self.fill(
                "Then {} again",
                &[&self.between((limits.resume, limits.stop))],
            );
        }
        let stops = if limits.on {
            self.fill("Stops at {}%", &[&limits.stop.to_string()])
        } else {
            self.say("Charges to 100%")
        };
        let more = match model.reserve_guard() {
            Guard::Spared => self.say("not hibernating now"),
            Guard::Blocked => self.say("hibernating is blocked"),
            Guard::On => {
                let at = model.reserve().map_or(0, |it| it.at);
                self.fill("hibernates at {}%", &[&at.to_string()])
            }
            Guard::Off | Guard::Cannot | Guard::NotKnown => String::new(),
        };
        self.both(stops, more)
    }

    fn health_at_rest(&self) -> String {
        let packs = self.model.battery.as_ref().map(|it| &it.packs);
        let packs: Vec<_> = packs.into_iter().flatten().collect();
        let holds = |pack: &Pack| health(pack).map(|it| it.to_string());
        if let [pack] = packs[..] {
            return match holds(pack) {
                Some(share) => self.fill("Holds {}% of what it held new", &[&share]),
                None => self.say("Its health is not known"),
            };
        }
        let known = packs.iter().filter_map(|pack| {
            let share = holds(pack)?;
            Some(self.fill("{} holds {}%", &[&string(&pack.key), &share]))
        });
        let known = known.fold(String::new(), |all, one| self.both(all, one));
        let known = if known.is_empty() {
            self.say("Its health is not known")
        } else {
            known
        };
        // Those there is no room for.
        let more = match self.model.unshown {
            0 => String::new(),
            1 => self.say("1 more battery"),
            count => self.fill("{} more batteries", &[&count.to_string()]),
        };
        self.both(known, more)
    }

    fn used_at_rest(&self) -> String {
        match self.model.sums() {
            Sums::Reading | Sums::Adding => self.say("Adding it up"),
            Sums::Nothing => self.say("Nothing used yet"),
            Sums::Failed => self.say("The app service does not answer"),
            Sums::Known(sum) => {
                let since = self.say(match self.model.period {
                    Period::Week => "7 days",
                    Period::Charge => "Since charge",
                });
                let first = sum.lines.first();
                let most = first.map_or_else(String::new, |line| {
                    let share = percent_of(line.energy, sum.total);
                    format!("{} {share}%", self.who(line))
                });
                self.both(since, most)
            }
        }
    }

    fn mode_at_rest(&self, mode: Mode) -> String {
        let model = self.model;
        let Some(modes) = &model.modes else {
            return self.say("The power service does not answer");
        };
        if let Some(hold) = &modes.held {
            let mode = self.mode(hold.mode);
            return self.fill("{} holds {}", &[&string(&hold.app), &mode]);
        }
        let on = modes.on == mode;
        if let (true, Some(cause)) = (on, modes.limited) {
            return self.fill("Limited: {}", &[&self.cause(cause)]);
        }
        if model.switching() == Some(mode) {
            let until = self.fill("{} until then", &[&self.mode(modes.on)]);
            return self.both(self.say("Asked for"), until);
        }
        if model.levels_wait() {
            return self.say("Levels wait: you picked a mode");
        }
        let levels = model.levels();
        let level = match model.level() {
            Zone::Low => levels.map(|it| (it.low, "low battery")),
            Zone::Critical => levels.map(|it| (it.critical, "critical battery")),
            Zone::Normal => None,
        };
        if let Some((level, name)) = level.filter(|(it, _)| on && it.does == Does::Use(mode)) {
            let since = self.fill("On since {}%", &[&level.at.to_string()]);
            return self.both(since, self.say(name));
        }
        if on {
            return self.say("You picked it");
        }
        match model.comes_at(mode) {
            Some(at) => self.fill("Comes by itself at {}%", &[&at.to_string()]),
            None => self.say("Only when you pick it"),
        }
    }

    fn rest_at_rest(&self, rest: Rest) -> String {
        let model = self.model;
        if model.can(rest) == Can::No {
            return self.cannot(rest).text().to_string();
        }
        if model.blocks(rest).is_some() {
            return self.blocks_at_rest();
        }
        if rest == Rest::Lock {
            return self.say("Locks before every sleep");
        }
        let Some(span) = model.times_now().filter(|_| model.dozes()) else {
            return self.say("Automatic sleep is not available");
        };
        if model.can(rest) == Can::Asks {
            return self.say("Asks for your password first");
        }
        let idle = |time: i64| self.fill("after {} idle", &[&self.after(time)]);
        let pair = battery_core::idle::pair(&span);
        if rest == Rest::Suspend {
            let first = match pair.suspend {
                0 => self.say("Never by itself"),
                time => self.fill("After {} idle", &[&self.after(time)]),
            };
            let lid = model.times().map_or(Lid::System, |it| it.lid);
            return self.both(first, self.fill("lid: {}", &[&small(&self.lid(lid))]));
        }
        if model.reserve_guard() == Guard::Spared {
            return self.say("Not by itself until it has charged");
        }
        let reserve = model
            .reserve()
            .filter(|it| it.on && model.battery.is_some());
        let first = match reserve {
            Some(reserve) => self.fill("At {}%", &[&reserve.at.to_string()]),
            None if model.battery.is_some() && model.reserve_guard() == Guard::NotKnown => {
                self.say("At a low battery: not known")
            }
            None => self.say("Not at a low battery"),
        };
        let second = match total(pair) {
            0 => String::new(),
            time => idle(time),
        };
        self.both(first, second)
    }

    pub fn lid(&self, lid: Lid) -> String {
        let named = LIDS.iter().find(|(it, _)| *it == lid);
        self.say(named.map_or("", |(_, name)| name))
    }

    // ---- Why the search has found it ----

    /// More words by which the search finds a row, whatever its state.
    pub fn row_words(&self, row: Row) -> String {
        self.say(match row {
            Row::Battery => {
                "charge history health cycles serial watts time charging protect limits stop \
                 resume low critical notify calibrate protection levels energy applications apps \
                 usage"
            }
            Row::Mode(_) => "power mode profile tuning gpu trickle",
            Row::Rest(Rest::Lock) => "screen power",
            Row::Rest(_) => "sleep lid idle automatic power",
        })
    }

    /// Words that are true of it now.
    pub fn row_words_now(&self, row: Row) -> String {
        let model = self.model;
        let mut words: Vec<String> = Vec::new();
        let mut add = |is: bool, word: &str| {
            if is {
                words.push(self.say(word));
            }
        };
        match row {
            Row::Battery => {
                let Some(battery) = &model.battery else {
                    return String::new();
                };
                let protected = model.is_protected();
                add(protected, "protected");
                add(!protected, "unprotected");
                add(battery.plugged, "plugged in charger");
                add(!battery.plugged, "unplugged discharging");
                add(model.is_draining(), "draining weak");
                add(model.level() == Zone::Low, "low battery");
                add(model.level() == Zone::Critical, "critical battery");
                add(model.is_old(), "old");
                add(model.this().is_some_and(|it| it.once), "once");
            }
            Row::Mode(_) => {}
            Row::Rest(rest) => {
                let end = model.rest_end(rest);
                let can = end != RestEnd::NotPossible;
                add(
                    rest == Rest::Hibernate && model.battery.is_some() && can,
                    "critical",
                );
                add(!can, "impossible");
                add(end == RestEnd::NotKnown, "unknown");
                add(end == RestEnd::Blocked, "blocked");
                add(end == RestEnd::Empty, "ready");
            }
        }
        let now = self.now_of(row);
        if !now.starts_with(&self.say("Not ")) {
            words.push(now);
        }
        words.join(" ")
    }

    /// What stands under the name of a row.
    pub fn now_of(&self, row: Row) -> String {
        match row {
            Row::Battery => self.battery_now(),
            Row::Mode(mode) => self.mode_now(mode),
            Row::Rest(rest) => self.rest_now(rest),
        }
    }

    /// Why the search has found a row, if the row does not show it.
    pub fn found(&self, row: Row, word: &str) -> Option<String> {
        if word.is_empty() || folded(&self.row(row)).contains(word) {
            return None;
        }
        let begins = |text: &str| {
            let mut parts = text.split_whitespace();
            parts.any(|part| folded(part).starts_with(word))
        };
        let model = self.model;
        let now = self.now_of(row);
        let own = now.split(" · ").next().unwrap_or_default().to_owned();
        let said = |text: &str| begins(&self.say(text));
        if row == Row::Battery && said("plugged unplugged charger charge discharging") {
            let plugged = model.battery.as_ref().is_some_and(|it| it.plugged);
            if !begins(&own) {
                let plug = if plugged { "Plugged in" } else { "" };
                return Some(self.both(self.say(plug), own));
            }
        }
        if word.chars().count() > 1 && begins(&own) {
            let charge = model.battery.as_ref().map(|it| format!("{}%", it.percent));
            return Some(match charge.filter(|_| row == Row::Battery) {
                Some(charge) if !own.contains('%') => self.both(own, charge),
                _ => own,
            });
        }
        let levels = model.levels();
        let level = |name: &str, level: Option<battery_core::seam::Level>| {
            let level = level?;
            let at = self.fill(name, &[&level.at.to_string()]);
            Some(if level.on {
                at
            } else {
                self.both(at, self.say("off"))
            })
        };
        if row == Row::Battery {
            if said("low") {
                return level("Low battery at {}%", levels.map(|it| it.low));
            }
            if said("critical") {
                return level("Critical battery at {}%", levels.map(|it| it.critical));
            }
            if said("protect protection limits stop resume charging") {
                return Some(match model.limits() {
                    None => self.why(Why::NoLimits).text().to_string(),
                    Some(limits) => {
                        let range = Self::range((limits.resume, limits.stop));
                        let on = if limits.on {
                            "Limits {}"
                        } else {
                            "Limits {}, off"
                        };
                        self.fill(on, &[&range])
                    }
                });
            }
            if said("notify") {
                let on = levels.is_some_and(|it| it.full);
                let on = self.say(if on { "on" } else { "off" });
                let goal = model.goal().to_string();
                return Some(self.fill("Tells you at {}%: {}", &[&goal, &on]));
            }
            if said("calibrate") {
                return Some(match model.why(Wish::Calibrate) {
                    None => self.say("Alt C calibrates"),
                    Some(why) => self.fill("Calibrate: {}", &[&small(self.why(why).text())]),
                });
            }
            if said("health cycles serial") {
                return self.pack_line(model.this()?);
            }
        }
        if let Row::Rest(rest) = row {
            if said("critical") {
                return Some(self.reserve(None));
            }
            if said("lid") {
                let lid = model.times()?.lid;
                return Some(self.fill("Lid closed: {}", &[&self.lid(lid)]));
            }
            if said("sleep idle automatic") {
                return Some(self.rest_at_rest(rest));
            }
        }
        if matches!(row, Row::Mode(_)) && said("tuning gpu trickle") {
            return Some(self.say("Hardware tuning is on this page"));
        }
        None
    }

    /// "87% health · 210 cycles"
    pub fn pack_line(&self, pack: &Pack) -> Option<String> {
        let share = health(pack).map(|it| self.fill("{}% health", &[&it.to_string()]));
        let cycles = pack
            .cycles
            .map(|it| self.fill("{} cycles", &[&it.to_string()]));
        let line = self.both(share.unwrap_or_default(), cycles.unwrap_or_default());
        if line.is_empty() {
            None
        } else if self.model.has_several() {
            Some(format!("{}: {line}", string(&pack.key)))
        } else {
            Some(line)
        }
    }

    // ---- The history ----

    /// How a level on the way is called there: "Low", "Hibernates", "Empty".
    pub fn mile(&self, mile: &Ahead) -> String {
        self.say(match (mile.mile, mile.vain) {
            (Mile::Low, _) => "Low",
            (Mile::Critical, _) => "Critical",
            (_, true) if self.model.reserve_guard() == Guard::Spared => "Not now",
            (_, true) => "Blocked",
            (Mile::Hibernate, _) => "Hibernates",
            (Mile::End, _) => match mile.percent {
                0 => "Empty",
                100 => "Full",
                _ => "Stops",
            },
        })
    }

    /// The same as a sentence.
    fn about_mile(&self, mile: &Ahead) -> String {
        let name = self.say(match mile.mile {
            Mile::Hibernate if mile.vain => return self.reserve(None),
            Mile::Low => "Low battery",
            Mile::Critical => "Critical battery",
            Mile::Hibernate => "Hibernates",
            Mile::End if mile.percent == 0 => "Empty",
            Mile::End if mile.percent == 100 => "Full",
            Mile::End => {
                let at = mile.percent.to_string();
                let name = self.fill("Stops at {}%", &[&at]);
                return self.when_in(&name, mile.at);
            }
        });
        self.when_in(&name, mile.at)
    }

    fn when_in(&self, name: &str, at: i64) -> String {
        let first = self.fill("{} in {}", &[name, &self.until(at)]);
        self.both(first, self.when(at))
    }

    /// What changed while the computer was off: "Off 1 h 30 min", "+12% while off".
    pub fn while_off(&self, spot: &Spot) -> Option<String> {
        let Spot::Off {
            from, to, was, is, ..
        } = *spot
        else {
            return None;
        };
        let change = i64::from(is) - i64::from(was);
        Some(match change {
            0 => self.fill("Off {}", &[&self.long(to.saturating_sub(from))]),
            _ => {
                let sign = if change > 0 { "+" } else { "−" };
                let change = format!("{sign}{}", change.abs());
                self.fill("{}% while off", &[&change])
            }
        })
    }

    /// A place of the history as a sentence.
    pub fn spot(&self, spot: &Spot) -> String {
        match *spot {
            Spot::Point {
                at, percent, flow, ..
            } => {
                let charge = format!("{percent}%");
                let first = self.both(self.when(at), charge);
                self.both(first, self.flow(flow))
            }
            Spot::Off {
                from, to, was, is, ..
            } => {
                let until = if self.day(from) == self.day(to) {
                    self.clock(to)
                } else {
                    self.when(to)
                };
                let off = self.fill("Off {} to {}", &[&self.when(from), &until]);
                let change = if was == is {
                    format!("{is}%")
                } else {
                    self.fill("{} to {}%", &[&was.to_string(), &is.to_string()])
                };
                self.both(off, change)
            }
            Spot::Ahead(mile) => self.about_mile(&mile),
        }
    }

    /// What the history says while it is marked.
    pub fn history(&self) -> String {
        if self.model.ahead().is_empty() {
            self.say("← → walks through the past")
        } else {
            self.say("← the past · → what comes")
        }
    }

    // ---- The energy ----

    /// Whose energy it is.
    pub fn who(&self, line: &Usage) -> String {
        match &line.who {
            Who::App(name) | Who::Within(name) => string(name),
            Who::Others => self.say("Other"),
            Who::Rest => self.say("the rest"),
        }
    }

    /// A line of the energy as a sentence.
    pub fn usage(&self, line: &Usage, total: i64) -> String {
        let much = self.fill("{} Wh", &[&self.finely(line.energy)]);
        let who = self.who(line);
        match line.who {
            Who::App(_) | Who::Others => {
                let share = self.part(line.energy, total);
                format!("{who} · {much} · {share}")
            }
            _ => self.both(self.fill("In Other: {}", &[&who]), much),
        }
    }

    pub fn sure(&self, sure: Sure) -> String {
        let how = self.say(match sure {
            Sure::Low => "low",
            Sure::Medium => "medium",
            Sure::High => "high",
        });
        self.fill("Estimated · {} confidence", &[&how])
    }

    // ---- The levels ----

    /// How it stands with hibernating at a level: never a promise while it does not hold.
    /// `at` is another one than the saved.
    pub fn reserve(&self, at: Option<u32>) -> String {
        let model = self.model;
        let Some(mut reserve) = model.reserve() else {
            return match model.reserve_guard() {
                Guard::NotKnown => self.why(Why::NotKnown),
                _ => self.cannot(Rest::Hibernate),
            }
            .text()
            .to_string();
        };
        reserve.at = at.unwrap_or(reserve.at);
        let level = reserve.at.to_string();
        let but = match model.guard(&reserve) {
            Guard::Cannot | Guard::NotKnown => {
                return self.cannot(Rest::Hibernate).text().to_string();
            }
            Guard::On => return self.fill("Hibernates at {}%", &[&level]),
            Guard::Off => "off",
            Guard::Blocked => "blocked now",
            Guard::Spared => "not now",
        };
        self.both(self.fill("Hibernate at {}%", &[&level]), self.say(but))
    }

    /// What a low level is, while its number is marked.
    pub fn starts(&self, line: Line, on: bool) -> String {
        let starts = self.say(match line {
            Line::Low => "Low battery starts here",
            _ => "Critical battery starts here",
        });
        self.both(starts, self.say(if on { "0 to 100" } else { "off" }))
    }

    /// Would hibernating at this charge count down as soon as it is on?
    pub fn is_below(&self, at: u32) -> bool {
        let battery = self.model.battery.as_ref();
        battery.is_some_and(|it| it.percent <= at && !it.plugged)
    }

    /// What the question before hibernating by itself says.
    pub fn before_hibernating(&self, at: u32, warn: u32) -> String {
        let model = self.model;
        match &model.battery {
            Some(it) if self.is_below(at) && !model.is_old() => {
                let now = it.percent.to_string();
                self.fill("Counts down at once: {}% now", &[&now])
            }
            _ => self.fill("Warns {} s before · you can cancel", &[&warn.to_string()]),
        }
    }

    /// How the levels stand with the modes.
    pub fn by_charge(&self) -> String {
        self.say(match self.model.by_charge() {
            ByCharge::NotPossible => "Not possible",
            ByCharge::Off => "Off",
            ByCharge::TellsOnly => "Tells only",
            ByCharge::Waits => "Waits",
            ByCharge::Failed => "Failed",
            ByCharge::Switches => "Switches",
        })
    }

    /// What a level does.
    pub fn does(&self, line: Line, does: Does) -> String {
        let tells = self.say("Tells you");
        let (Does::Use(mode), Some(modes)) = (does, &self.model.modes) else {
            return self.say("Tells you, keeps the mode");
        };
        if modes.held.is_some() || !modes.follows {
            return self.both(tells, self.say("switching waits"));
        }
        let zone = match line {
            Line::Low => Zone::Low,
            _ => Zone::Critical,
        };
        if modes.stuck && self.model.zone() == zone && self.model.switching().is_none() {
            return self.both(tells, self.fill("{} was not set", &[&self.mode(mode)]));
        }
        self.fill("Tells you, and switches to {}", &[&self.mode(mode)])
    }

    /// What the limits do, while they are marked.
    pub fn limits_now(&self) -> String {
        let Some(limits) = self.model.limits() else {
            return self.why(Why::NoLimits).text().to_string();
        };
        let wanted = Self::range((limits.resume, limits.stop));
        if !limits.on {
            return self.fill("Limits {} · protection is off", &[&wanted]);
        }
        if self.model.this().is_some_and(|it| it.once) {
            return self.say("Limits wait · charging to 100% once");
        }
        let Some(holds) = limits.holds else {
            return self.say("Charges between these two");
        };
        let holds = Self::range(holds);
        let sentence = if self.model.is_busy(battery_core::model::Kind::Battery) {
            "Asked for {} · still {}"
        } else {
            "Asked for {} · battery keeps {}"
        };
        self.fill(sentence, &[&wanted, &holds])
    }

    /// What is in the hand, as a sentence.
    pub fn draft(&self) -> Option<String> {
        self.draft_of(self.model.draft?)
    }

    /// The same of a draft that may be another one.
    pub fn draft_of(&self, draft: Draft) -> Option<String> {
        let model = self.model;
        match draft {
            Draft::Moment(place) => model.spot(place).map(|it| self.spot(&it)),
            Draft::App(place) => match model.sums() {
                Sums::Known(sum) => Some(self.usage(sum.lines.get(place)?, sum.total)),
                _ => None,
            },
            Draft::Limits(draft) => {
                let (name, at) = if draft.stops {
                    ("Stop at {}% · ← → the other", draft.stop)
                } else {
                    ("Resume at {}% · ← → the other", draft.resume)
                };
                let at = at.map_or_else(String::new, |it| it.to_string());
                Some(self.fill(name, &[&at]))
            }
            Draft::Level(draft) => {
                let at = draft.at?;
                let (first, on) = match draft.line {
                    Line::Low => ("Low at {}%", model.levels()?.low.on),
                    Line::Critical => ("Critical at {}%", model.levels()?.critical.on),
                    _ => {
                        let reserve = model.reserve()?;
                        let said = self.reserve(Some(at));
                        let counts = battery_core::seam::Reserve { at, ..reserve };
                        let then = model
                            .reaches(at)
                            .filter(|_| model.guard(&counts) == Guard::On);
                        return Some(self.about(said, then));
                    }
                };
                let first = self.fill(first, &[&at.to_string()]);
                Some(if on {
                    self.about(first, model.reaches(at))
                } else {
                    self.both(first, self.say("off"))
                })
            }
            Draft::Idle(draft) => Some(self.handle(&draft)),
        }
    }

    fn about(&self, said: String, at: Option<i64>) -> String {
        match at {
            Some(at) => self.both(said, self.fill("about {}", &[&self.when(at)])),
            None => said,
        }
    }

    /// A handle on the line of idle time.
    fn handle(&self, draft: &IdleDraft) -> String {
        let model = self.model;
        let at = stands(draft.pair, draft.hand);
        let time = self.after(at);
        let blocked = |rest, said: String| {
            if model.blocks(rest).is_some() {
                self.both(said, self.say("blocked now"))
            } else {
                said
            }
        };
        match draft.hand {
            Hand::Suspend if at == 0 => self.say("Never suspends by itself"),
            Hand::Suspend => blocked(Rest::Suspend, self.fill("Suspends after {}", &[&time])),
            Hand::Hibernate if at == 0 => self.say("Never hibernates by itself"),
            Hand::Hibernate if draft.pair.suspend > 0 => {
                blocked(Rest::Hibernate, self.fill("Hibernates after {}", &[&time]))
            }
            Hand::Hibernate => match model.times() {
                Some(times) if times.lid == Lid::Both => {
                    self.fill("Hibernates {} after the lid", &[&time])
                }
                _ => self.fill("Kept for the lid: {}", &[&time]),
            },
        }
    }

    /// What an idle line says while it is marked.
    pub fn idle(&self, times: &Idle, plugged: bool) -> String {
        if plugged && times.same && self.model.battery.is_some() {
            return self.say("Same as on battery");
        }
        let span = if plugged {
            times.plugged
        } else {
            times.battery
        };
        let pair = battery_core::idle::pair(&span);
        if pair.suspend > 0 {
            let said = self.fill("Suspends after {}", &[&self.after(pair.suspend)]);
            return if self.model.blocks(Rest::Suspend).is_some() {
                self.both(said, self.say("blocked now"))
            } else {
                said
            };
        }
        if times.lid != Lid::Both {
            return self.say("Never suspends by itself");
        }
        match pair.more {
            0 => self.say("Lid only: never hibernates"),
            more => self.fill("Lid only: hibernates after {}", &[&self.after(more)]),
        }
    }

    // ---- What has happened ----

    fn done(&self, want: Want) -> (String, Tone) {
        let model = self.model;
        let good = |text: &str| (self.say(text), Tone::Ok);
        let text = match want {
            Want::Protect(id, true) => {
                let to = self.between(self.limits_of(id));
                self.of(id, "Protected: {}", "{} protected: {}", &[&to])
            }
            Want::Protect(id, _) => {
                self.of(id, "Charges to 100% now", "{} charges to 100% now", &[])
            }
            Want::Limits(id, resume, stop) => {
                let to = self.between((resume, stop));
                self.of(id, "Limits are {}", "{} limits are {}", &[&to])
            }
            Want::Once(id) => self.of(id, "Charges to 100% once", "{} charges to 100% once", &[]),
            Want::Pause(_, true) => return good("Charging is paused"),
            Want::Pause(..) => return good("May charge again"),
            Want::Calibrate(_, true) => return good("Calibrating: draining to 1%"),
            Want::Calibrate(..) => return good("Calibrating stopped, limits are back"),
            Want::Mode(mode) => {
                let on = self.fill("{} is on", &[&self.mode(mode)]);
                if model.levels_wait() {
                    self.both(on, self.say("levels wait"))
                } else {
                    on
                }
            }
            Want::Follow => return good("Levels switch again"),
            Want::Tune(tune, on) => {
                let sentence = if on { "{} is on" } else { "{} is off" };
                self.fill(sentence, &[&self.tune(tune)])
            }
            Want::Levels(_) => return good("Levels are saved"),
            Want::Reserve(reserve) if reserve.on => {
                let at = reserve.at.to_string();
                match model.guard(&reserve) {
                    Guard::Blocked => self.fill("Set to {}% · blocked now", &[&at]),
                    _ => self.fill("Hibernates by itself at {}%", &[&at]),
                }
            }
            Want::Reserve(_) => return good("No longer hibernates by itself"),
            Want::Idle(_) => return good("Sleep times are saved"),
            Want::Rest(Rest::Lock) => return good("Locked and open again"),
            Want::Rest(Rest::Suspend) => return good("Suspended, awake again"),
            Want::Rest(Rest::Hibernate) => return good("Hibernated, awake again"),
            Want::Awake(true) => return good("Stays awake now"),
            Want::Awake(false) => match model.blocks(Rest::Suspend) {
                Some(_) => {
                    let app = self.blocker().unwrap_or_default().0;
                    self.fill("{} still blocks sleep", &[&app])
                }
                None => return good("May sleep again"),
            },
            Want::Spare => return good("Not hibernating this time"),
            Want::Read | Want::Past | Want::Used(_) => return good("Up to date"),
        };
        (text, Tone::Ok)
    }

    /// Something that has happened, and how it sounds.
    pub fn word(&self, word: &Word) -> (String, Tone) {
        let warn = |text: &str| (self.say(text), Tone::Warn);
        match *word {
            Word::Why(why) => (self.why(why).text().to_string(), Tone::Why),
            Word::Done(want) => self.done(want),
            Word::Failed(want, true) => {
                (self.fill("{}: no answer", &[&self.thing(want)]), Tone::Warn)
            }
            Word::Failed(want, false) => (self.not_done(want), Tone::Err),
            Word::Dropped(want, true) => (
                self.fill("{} left as it is", &[&self.thing(want)]),
                Tone::Plain,
            ),
            Word::Dropped(Want::Limits(id, ..), _) => {
                let keeps = self.model.keeps_of(id).unwrap_or((0, 100));
                let left = self.fill("Limits left at {}", &[&self.between(keeps)]);
                (left, Tone::Plain)
            }
            Word::Dropped(Want::Idle(idle), _) => {
                (self.fill("Still {}", &[&self.times(&idle)]), Tone::Plain)
            }
            Word::Dropped(..) => (self.say("Dropped"), Tone::Plain),
            Word::Took(id, resume, stop) => {
                let took = self.between((resume, stop));
                (
                    self.of(id, "Battery took {}", "{} took {}", &[&took]),
                    Tone::Warn,
                )
            }
            Word::Reached(zone) => {
                let which = self.say(match zone {
                    Zone::Critical => "Critical battery",
                    _ => "Low battery",
                });
                let on = self.model.mode_on().filter(|_| self.model.levels_switch());
                let on = on.map(|mode| self.fill("{} on", &[&self.mode(mode)]));
                (self.both(which, on.unwrap_or_default()), Tone::Warn)
            }
            Word::Counts => {
                let seconds = self.model.counts().unwrap_or(0).to_string();
                (self.fill("Hibernates in {} s", &[&seconds]), Tone::Warn)
            }
            Word::TimeUp => warn("Hibernating now"),
            Word::Read => (self.say("Up to date"), Tone::Ok),
            Word::NotRead => warn("Not read · no answer"),
            Word::Gone => warn("The power service does not answer"),
            Word::Back => (self.say("The power service is back"), Tone::Ok),
        }
    }

    /// What is said at the end of a turn, and whether aloud: some of it stands in the
    /// line at the bottom anyway.
    pub fn turn(&self, turn: &Turn) -> Option<(String, Tone, bool)> {
        let word = turn.says.as_ref()?;
        let (text, tone) = self.word(word);
        let quiet = matches!(
            word,
            Word::Gone | Word::Failed(..) | Word::Counts | Word::TimeUp
        );
        Some((text, tone, !quiet))
    }

    /// Everything the battery is, for those who do not see its picture.
    pub fn whole(&self, battery: &Battery) -> String {
        let end = match battery.outlook {
            Outlook::Ends { .. } => self.battery_now(),
            _ => self.doing(),
        };
        format!("{}%, {end}", battery.percent)
    }
}

/// The same sentence in the middle of another one.
pub fn small(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters
        .next()
        .map(|it| it.to_lowercase().collect::<String>());
    first.unwrap_or_default() + letters.as_str()
}

/// How long ago, for a place of the history.
pub fn hours(ago: i64) -> f64 {
    -(ago as f64) / (60. * MINUTE as f64)
}
