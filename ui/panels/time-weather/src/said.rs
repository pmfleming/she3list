//! What the core tells, in words.

use frame::words::Words;
use kit::because;
use kit::reason::{Because, Name, Reason};
use kit_core::core::say::Tone;
use kit_core::desk::words::string;
use time_weather_core::date::{self, DAY, HOUR, Minute, day_of, local, time_of};
use time_weather_core::find::Net;
use time_weather_core::model::{City, Doing, Model, Tab};
use time_weather_core::news::Turn;
use time_weather_core::seam::{CityId, Told};
use time_weather_core::shift::{Bad, Shift};
use time_weather_core::show::{Say, Why, Word, degrees};
use time_weather_core::sky::{self, Falls, Outlook, Weather, When, air_at, when};

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A time of day, from the minute of the day.
pub fn hour(minute: u32) -> String {
    format!("{:02}:{:02}", minute / 60 % 24, minute % 60)
}

/// A temperature, from tenths of a degree.
pub fn warmth(tenths: i32) -> String {
    let whole = degrees(tenths);
    let sign = if whole < 0 { "−" } else { "" };
    format!("{sign}{}°", whole.unsigned_abs())
}

/// "+1" for another day, nothing for the same.
pub fn day_ahead(days: i64) -> String {
    match days {
        0 => String::new(),
        1.. => format!("+{days}"),
        _ => format!("−{}", days.unsigned_abs()),
    }
}

/// "+1", or "+5:45": how far a clock is from another one.
pub fn ahead(minutes: i64) -> String {
    let sign = if minutes < 0 { "−" } else { "+" };
    let (hours, left) = date::split(minutes.saturating_abs(), HOUR);
    match (hours, left) {
        (0, 0) => String::new(),
        (_, 0) => format!("{sign}{hours}"),
        _ => format!("{sign}{hours}:{left:02}"),
    }
}

/// The panel's words and its record, which is all a sentence needs.
#[derive(Clone, Copy)]
pub struct Voice<'a> {
    pub words: &'a Words,
    pub model: &'a Model,
}

impl Voice<'_> {
    fn say(&self, text: &str) -> String {
        self.words.say(text)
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

    fn fill(&self, sentence: &str, parts: &[&str]) -> String {
        self.words.fill(sentence, parts)
    }

    /// "8 h 05", "8 h", "12 min".
    pub fn long(&self, minutes: i64) -> String {
        let (hours, left) = date::split(minutes.max(0), HOUR);
        match (hours, left) {
            (0, _) => self.fill("{} min", &[&left.to_string()]),
            (_, 0) => self.fill("{} h", &[&hours.to_string()]),
            _ => self.fill("{} h {}", &[&hours.to_string(), &format!("{left:02}")]),
        }
    }

    /// The day of the week, whole.
    pub fn weekday(&self, day: i64) -> String {
        self.say(DAYS[date::weekday(day) as usize % 7])
    }

    /// Its first three letters.
    pub fn short_day(&self, day: i64) -> String {
        self.weekday(day).chars().take(3).collect()
    }

    /// "Friday 2 January"
    pub fn date(&self, day: i64) -> String {
        let date = date::date(day);
        let month = self.say(MONTHS[(date.month.max(1) - 1) as usize % 12]);
        let parts = [self.weekday(day), date.day.to_string(), month];
        self.fill("{} {} {}", &[&parts[0], &parts[1], &parts[2]])
    }

    /// "Thu 04:00", "15:00", or "later" if nobody knows the clock then.
    pub fn when(&self, when: When) -> String {
        let day = when.day.map(|day| self.short_day(day));
        let time = when.time.map(hour);
        match (day, time) {
            (Some(day), Some(time)) => self.fill("{} {}", &[&day, &time]),
            (Some(one), None) | (None, Some(one)) => one,
            (None, None) => self.say("later"),
        }
    }

    /// "in 8 h"
    pub fn ahead_of_now(&self, minutes: i64) -> String {
        self.fill("in {}", &[&self.long(minutes)])
    }

    /// The name of a city; with its region if another one has the same.
    pub fn name(&self, city: &City) -> String {
        string(&self.model.name_of(city))
    }

    fn name_of(&self, id: CityId) -> String {
        self.model
            .city(id)
            .map_or_else(String::new, |it| self.name(it))
    }

    /// Its region and country.
    pub fn whereabouts(&self, told: &Told) -> String {
        let parts = [string(&told.region), string(&told.country)];
        let parts: Vec<_> = parts.into_iter().filter(|it| !it.is_empty()).collect();
        parts.join(", ")
    }

    /// "UTC+1"
    pub fn utc(&self, told: &Told) -> String {
        told.clock.map_or_else(
            || "–".into(),
            |clock| format!("UTC{}", ahead(clock.offset.into())),
        )
    }

    /// The sky in one word.
    pub fn sky(&self, weather: Weather) -> String {
        self.say(match weather {
            Weather::Unknown => "Not known",
            Weather::Clear => "Clear",
            Weather::MostlyClear => "Mostly clear",
            Weather::PartlyCloudy => "Partly cloudy",
            Weather::Overcast => "Overcast",
            Weather::Fog => "Fog",
            Weather::Drizzle => "Drizzle",
            Weather::Rain => "Rain",
            Weather::Showers => "Showers",
            Weather::Snow => "Snow",
            Weather::SnowShowers => "Snow showers",
            Weather::Storm => "Thunderstorm",
        })
    }

    /// Words by which the search finds it.
    pub fn sky_words(&self, weather: Weather) -> String {
        self.say(match weather {
            Weather::Clear | Weather::MostlyClear => "clear sun",
            Weather::PartlyCloudy | Weather::Overcast => "cloud",
            Weather::Fog => "mist",
            Weather::Drizzle | Weather::Showers | Weather::Storm => "rain wet",
            Weather::Rain => "wet",
            _ => "",
        })
    }

    /// "0.4 mm", from hundredths; nothing if it is hardly any.
    pub fn falls(&self, hundredths: u32) -> String {
        let much = match hundredths {
            0..10 => return String::new(),
            10..1000 => format!("{:.1}", f64::from(hundredths) / 100.),
            _ => (hundredths.saturating_add(50) / 100).to_string(),
        };
        self.fill("{} mm", &[&much])
    }

    /// What is under way. It is also why something else has to wait.
    pub fn doing(&self, doing: Doing) -> Reason {
        let name = self
            .model
            .errand
            .as_ref()
            .map_or_else(String::new, |it| string(&it.name));
        let with = |sentence| self.because_of(sentence, [&name]);
        match doing {
            Doing::Saving(_) => with(because!("Saving {}")),
            Doing::Removing(_) => with(because!("Removing {}")),
            Doing::Setting(_) => with(because!("Setting {} as your place")),
            Doing::Holding(_) => with(because!("Keeping {} by hand")),
            Doing::Finding | Doing::Looking => self.because(because!("Finding your place")),
        }
    }

    /// Why something cannot be done.
    pub fn why(&self, why: Why) -> Reason {
        let named = |sentence, id| self.because_of(sentence, [&self.name_of(id)]);
        match why {
            Why::Down => self.because(because!("The service does not answer")),
            Why::NoCity => self.because(because!("No city found")),
            Why::Looking => self.because(because!("Still looking")),
            Why::Reading => self.because(because!("Reading already")),
            Why::Busy(doing) => self.doing(doing),
            Why::IsNow => self.because(because!("This is now")),
            Why::SaveFirst => self.because(because!("Save it first: Alt A")),
            Why::IsSaved(id) => named(because!("{} is saved"), id),
            Why::NotSaved => self.because(because!("Not saved, nothing to remove")),
            Why::IsHome => self.because(because!("Home cannot be removed")),
            Why::IsHere if self.model.place.doubt.is_some() => {
                self.because(because!("You were here, so it stays"))
            }
            Why::IsHere => self.because(because!("You are here, so it stays")),
            Why::PerhapsHere => self.because(because!("Perhaps you are here: Alt W first")),
            Why::HereNotSaved(id) => named(because!("{} is not saved yet"), id),
            Why::Paused => self.because(because!("Automatic is paused: Alt W resumes it")),
            Why::IsByHand(id) => named(because!("{} is set by hand"), id),
            Why::ByHand => self.because(because!("Set by hand: Alt W makes it automatic")),
            Why::NoPlace(id) => named(because!("Nobody told where {} is"), id),
            Why::NoHours => self.because(because!("No hours known")),
            Why::NoDays => self.because(because!("No days known")),
            Why::ClockChanges(at) => self.because_of(because!("Clocks change at {}"), [&hour(at)]),
            Why::NothingAfter(at) => {
                self.because_of(because!("Nothing known after {}"), [&self.when(at)])
            }
        }
    }

    /// Something that has happened, and how it sounds.
    pub fn word(&self, word: &Word) -> (String, Tone) {
        let with = |sentence, name| self.fill(sentence, &[&string(name)]);
        let good = |text| (text, Tone::Ok);
        let bad = |text| (text, Tone::Warn);
        match word {
            Word::Why(why) => (self.why(*why).text().to_string(), Tone::Why),
            Word::Saved(name) => good(with("{} saved", name)),
            Word::Removed(name) => good(with("{} removed", name)),
            Word::YouAreIn(name, true) => good(with("You are in {} · set by hand", name)),
            Word::YouAreIn(name, false) => good(with("You are in {} · found by itself", name)),
            Word::Stays(name) => good(with("{} stays until you change it", name)),
            Word::Still(name, false) => good(with("Still {}", name)),
            Word::Still(name, true) => good(with("Still {} · sources disagree", name)),
            Word::Disagree(name) => (with("GeoClue and IP disagree · {} kept", name), Tone::Plain),
            Word::NotDone(doing, name) => bad(with(
                match doing {
                    Doing::Saving(_) => "{} was not saved",
                    Doing::Removing(_) => "{} was not removed",
                    Doing::Setting(_) => "{} was not set as your place",
                    Doing::Holding(_) => "{} was not kept by hand",
                    Doing::Finding | Doing::Looking => "Your place was not found",
                },
                name,
            )),
            Word::NoAnswer(doing, name) => bad(with(
                match doing {
                    Doing::Saving(_) => "Nobody knows whether {} was saved · no answer",
                    Doing::Removing(_) => "Nobody knows whether {} was removed · no answer",
                    Doing::Setting(_) => "{} as your place was not confirmed",
                    Doing::Holding(_) => "Keeping {} was not confirmed",
                    Doing::Finding | Doing::Looking => "Your place was not found · no answer",
                },
                name,
            )),
            Word::Read => good(self.say("Forecasts read")),
            Word::NotRead => bad(self.say("Forecasts not read · no answer")),
            Word::Back => good(self.say("The time service is back")),
            Word::Gone => bad(self.say("The time service does not answer")),
        }
    }

    /// What is said at the end of a turn, and whether aloud: some of it stands in the
    /// line at the bottom anyway.
    pub fn turn(&self, turn: &Turn) -> Option<(String, Tone, bool)> {
        let word = turn.says.as_ref()?;
        let (text, tone) = self.word(word);
        Some((text, tone, !matches!(word, Word::Gone)))
    }

    /// "5 h ahead of Lima", "same time as Lima"
    pub fn far(&self, told: &Told) -> String {
        let Some(here) = self.model.here() else {
            return String::new();
        };
        let Some(far) = self.model.ahead(told, &here.told) else {
            return String::new();
        };
        let name = self.name(here);
        let long = self.long(far.saturating_abs());
        match far {
            0 => self.fill("same time as {}", &[&name]),
            1.. => self.fill("{} ahead of {}", &[&long, &name]),
            _ => self.fill("{} behind {}", &[&long, &name]),
        }
    }

    /// The day in its own words: "today", "tomorrow", "in 3 days".
    fn days_on(&self, days: i64) -> String {
        match days {
            0 => self.say("today"),
            1 => self.say("tomorrow"),
            days => self.fill("in {} days", &[&days.to_string()]),
        }
    }

    /// A day that is held.
    fn day(&self, day: i64, on: i64) -> String {
        self.fill("{}, {}", &[&self.date(day), &self.days_on(on)])
    }

    /// The line at the bottom. `found`: why the search has found the chosen city, and
    /// how many there are.
    pub fn bottom(&self, say: Say, found: impl Fn() -> String) -> String {
        let model = self.model;
        let words = string(&model.find.words);
        let this = model.this();
        let name = this.map_or_else(String::new, |it| self.name(it));
        match say {
            Say::Down => self.say("The time service does not answer"),
            Say::New => self.say("Asking for your cities"),
            Say::Doing(doing) => self.doing(doing).text().to_string(),
            Say::Reading => self.say("Reading the forecasts"),
            Say::Doubt(id) => self.fill("{} not confirmed · Alt W finds it", &[&self.name_of(id)]),
            Say::Paused => self.say("Automatic is paused · Alt W resumes"),
            Say::NoNetwork if this.is_some() => self.say("No network · saved cities only"),
            Say::NoNetwork => self.say("No network · nothing saved fits"),
            Say::NotSearched if this.is_some() => self.say("The search failed · saved cities only"),
            Say::NotSearched => self.say("The search failed · nothing saved fits"),
            Say::Old(hours) => self.fill(
                "Forecast {} h old · F5 reads again",
                &[&hours.max(1).to_string()],
            ),
            Say::Day(day, on) => self.day(day, on),
            Say::Moved(when, minutes) => {
                let when = match model.tab {
                    Tab::Weather => self.when(when),
                    Tab::Time => when.time.map_or_else(|| "–".into(), hour),
                };
                let far = self.ahead_of_now(minutes);
                self.fill("{} in {}, {}", &[&when, &name, &far])
            }
            Say::NothingKnown(when) => self.fill("Nothing known of {}", &[&self.when(when)]),
            Say::Looking => self.fill("Looking for {}", &[&words]),
            Say::NoneFits => self.say("No saved city fits"),
            Say::NothingFound => self.fill("Nothing found for {}", &[&words]),
            Say::SaveForWeather => self.say("Save it to see its weather"),
            Say::NotSaved => {
                let far = this.map_or_else(String::new, |it| self.far(&it.told));
                if far.is_empty() {
                    self.say("Not saved")
                } else {
                    self.fill("Not saved · {}", &[&far])
                }
            }
            Say::Found => found(),
            Say::Changes(_) | Say::SunStays(_) | Say::Sun(..) | Say::Clock => {
                this.map_or_else(String::new, |it| self.at_rest(it, say))
            }
            Say::Outlook(outlook) => self.outlook(outlook),
        }
    }

    /// The Time tab at rest: how far the clock is, and the sun.
    fn at_rest(&self, city: &City, say: Say) -> String {
        let is_here = self.model.is_here(city.id);
        let shown = |at| self.model.local(&city.told, at).map(time_of);
        let told = city.told.clock;
        let sun = match say {
            Say::Changes(at) => {
                // The clock shows it for the last time.
                let at = told.map(|clock| time_of(local(at, clock.offset)));
                self.fill("Clocks change at {}", &[&at.map_or("–".into(), hour)])
            }
            Say::SunStays(true) if is_here => self.say("No sunset these days"),
            Say::SunStays(false) if is_here => self.say("No sunrise these days"),
            Say::SunStays(true) => self.say("no sunset these days"),
            Say::SunStays(false) => self.say("no sunrise these days"),
            Say::Sun(up, at) if is_here => {
                let long = self.long(at.saturating_sub(self.model.minute()));
                self.fill(if up { "Sunrise in {}" } else { "Sunset in {}" }, &[&long])
            }
            Say::Sun(up, at) => {
                let time = shown(at).map_or("–".into(), hour);
                self.fill(if up { "sunrise {}" } else { "sunset {}" }, &[&time])
            }
            _ => String::new(),
        };
        let far = if is_here {
            String::new()
        } else {
            self.far(&city.told)
        };
        let parts = [far, sun];
        let parts: Vec<_> = parts.into_iter().filter(|it| !it.is_empty()).collect();
        let whole = parts.join(" · ");
        if whole.is_empty() && is_here {
            return self.say("You are here");
        }
        let mut letters = whole.chars();
        letters.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(letters).collect()
        })
    }

    fn hours(&self, hours: i64) -> String {
        match hours {
            1 => self.say("1 hour"),
            hours => self.fill("{} hours", &[&hours.to_string()]),
        }
    }

    /// The Weather tab at rest: what the hours to come mean.
    pub fn outlook(&self, outlook: Outlook) -> String {
        let of = |sentence, when| self.fill(sentence, &[&self.when(when)]);
        let long = |sentence, hours| self.fill(sentence, &[&self.hours(hours)]);
        match outlook {
            Outlook::Reading => self.say("Its forecast is being read"),
            Outlook::NoForecastYet => self.say("No forecast yet"),
            Outlook::NoForecast => self.say("No forecast · F5 reads again"),
            Outlook::NoHours => self.say("No hours known · F5 reads again"),
            Outlook::Partly { hours, days } => {
                let hours = (hours > 0).then(|| self.hours(hours as i64));
                let days = (days > 0).then(|| match days {
                    1 => self.say("1 day"),
                    days => self.fill("{} days", &[&days.to_string()]),
                });
                match (hours, days) {
                    (Some(hours), Some(days)) => {
                        self.fill("{} and {} not fully known", &[&hours, &days])
                    }
                    (hours, days) => {
                        let one = hours.or(days).unwrap_or_default();
                        self.fill("{} not fully known", &[&one])
                    }
                }
            }
            Outlook::Most { snow, at, falls } => {
                let sentence = if snow {
                    "Most snow {} · {}"
                } else {
                    "Most rain {} · {}"
                };
                self.fill(sentence, &[&self.when(at), &self.falls(falls)])
            }
            Outlook::DryFor(hours) => long("Dry for {}", hours),
            Outlook::WetFor(hours) => long("Wet for {}", hours),
            Outlook::PerhapsFor(hours) => long("Perhaps rain for {}", hours),
            Outlook::DryFrom(at) => of("Dry from {}", at),
            Outlook::DryBetween(from, to) => {
                self.fill("Dry {} to {}", &[&self.when(from), &self.when(to)])
            }
            Outlook::OnAndOff(Falls::Drizzle) => self.say("Drizzle on and off"),
            Outlook::OnAndOff(Falls::Rain) => self.say("Rain on and off"),
            Outlook::OnAndOff(Falls::Snow) => self.say("Snow on and off"),
            Outlook::GoesOn => self.say("Rain likely to go on"),
            Outlook::PerhapsFrom(at) => of("Perhaps rain from {}", at),
            Outlook::From(weather, at) => {
                self.fill("{} from {}", &[&self.sky(weather), &self.when(at)])
            }
        }
    }

    /// The digits that were typed: "15", "15:0".
    fn typed(&self) -> String {
        let typed = self.model.typed;
        let digits = format!("{:0wide$}", typed.number, wide = typed.count as usize);
        match (self.model.tab, digits.len()) {
            (Tab::Weather, 4) => format!("{}:{}", &digits[..2], &digits[2..]),
            _ => digits,
        }
    }

    /// Why the digits lead nowhere.
    pub fn bad(&self, bad: Bad) -> String {
        match bad {
            Bad::NoTime => self.say("A time from 00:00 to 23:59"),
            Bad::IsNow(at) => self.fill("It is {} now", &[&hour(at)]),
            Bad::ClockChanges(at) => self.fill("Clocks change before {}", &[&hour(at)]),
            Bad::NotKnown(at) => self.fill("Nothing known of {}", &[&hour(at)]),
        }
    }

    /// What there is to say of the picture while it has the marker: which moment, which
    /// city, and while it is open what the hand does.
    pub fn picture(&self, open: bool) -> String {
        let model = self.model;
        let Some(city) = model.this() else {
            return String::new();
        };
        let told = &city.told;
        let name = self.name(city);
        let now = model.minute();
        if open && model.typed.count > 0 {
            if let Some(bad) = model.typed.bad {
                return self.bad(bad);
            }
            let sentence = match model.tab {
                Tab::Time => "Time in {}: {}",
                Tab::Weather => "Weather in {} at {}",
            };
            return self.fill(sentence, &[&name, &self.typed()]);
        }
        let Shift { at, day } = model.shift;
        if let Some(day) = day {
            let today = model.today(told).unwrap_or(day);
            return self.day(day, day.saturating_sub(today));
        }
        let (Some(at), Some(clock)) = (at, told.clock) else {
            return match (model.tab, open) {
                (Tab::Time, true) => self.say("Move the day, or type a time"),
                (Tab::Weather, true) => self.say("Move along the hours, or the days"),
                (Tab::Time, false) => self.about(city, now),
                (Tab::Weather, false) => self.outlook(sky::outlook(told, now)),
            };
        };
        let far = self.ahead_of_now(at.saturating_sub(now));
        let words = when(clock, now, at);
        if model.tab == Tab::Weather {
            return match air_at(told, now, at) {
                Some(_) => self.fill("{}, {}", &[&self.when(words), &far]),
                None => self.fill("Nothing known of {}", &[&self.when(words)]),
            };
        }
        let time = words.time.map_or("–".into(), hour);
        if !open {
            return self.fill("{} in {}, {}", &[&time, &name, &far]);
        }
        match clock.until {
            Some(until) if at >= until.saturating_sub(15) => {
                let at = hour(time_of(local(until, clock.offset)));
                self.fill("The clocks change at {}", &[&at])
            }
            _ => self.fill("{}, {}", &[&time, &far]),
        }
    }

    /// A city in the picture of the time, while the pointer is on it.
    pub fn about(&self, city: &City, at: Minute) -> String {
        let model = self.model;
        let name = self.name(city);
        if model.is_here(city.id) {
            let sentence = if model.place.doubt.is_some() {
                "{} · you were here"
            } else {
                "{} · you are here"
            };
            return self.fill(sentence, &[&name]);
        }
        if model.local(&city.told, at).is_none() {
            return self.fill("{} · clocks change before then", &[&name]);
        }
        let far = self.far(&city.told);
        if far.is_empty() {
            return name;
        }
        format!("{name} · {far}")
    }

    /// Why the search has found a city, and how many there are. `seen`: saved cities in
    /// the list. `because` says why, if the name does not show it.
    pub fn found(&self, because: Option<String>, seen: usize) -> String {
        let model = self.model;
        let mut parts: Vec<String> = because.into_iter().collect();
        let count = seen.to_string();
        let own = model.here().is_some_and(|here| !here.told.saved);
        let saved = match seen {
            0 if own => self.say("not saved"),
            0 => self.say("none saved"),
            _ => self.fill("{} saved", &[&count]),
        };
        let found = model.found.len();
        parts.push(match model.find.net {
            Net::Off => self.fill("{} · one more letter looks further", &[&saved]),
            Net::Looking => self.fill("{}, looking further", &[&saved]),
            _ if found > 0 => self.fill("{}, {} found", &[&saved, &found.to_string()]),
            _ => self.fill("{}, none found", &[&saved]),
        });
        parts.join(" · ")
    }

    /// The picture of the time as a sentence, for those who do not see it.
    pub fn clock_of(&self, told: &Told) -> String {
        let shown = self.model.local(told, self.model.moment());
        shown.map_or_else(
            || "–".into(),
            |local| {
                let parts = [hour(time_of(local)), self.date(day_of(local))];
                self.fill("{}, {}", &[&parts[0], &parts[1]])
            },
        )
    }

    /// Under the name of a city: what it is to the owner.
    pub fn under(&self, city: &City) -> String {
        let model = self.model;
        let told = &city.told;
        let saved = told.saved;
        let twin = model.has_twin(city) && !told.region.is_empty();
        let whereabouts = if twin {
            string(&told.country)
        } else {
            self.whereabouts(told)
        };
        if model.is_here(city.id) {
            let mut parts = vec![self.say(if model.place.doubt.is_some() {
                "You were here"
            } else {
                "You are here"
            })];
            parts.extend((!saved).then(|| self.say("not saved")));
            parts.extend(told.home.then(|| self.say("home")));
            return parts.join(" · ");
        }
        let setting = Some(Doing::Setting(city.id));
        if model.errand.as_ref().map(|it| it.doing) == setting {
            self.say("Being set as your place")
        } else if model.is_doubted(city.id) {
            self.say("Perhaps you are here")
        } else if saved && told.home {
            self.say("Home")
        } else if saved {
            whereabouts
        } else {
            let place = if whereabouts.is_empty() {
                string(&told.zone)
            } else {
                whereabouts
            };
            self.fill("Not saved · {}", &[&place])
        }
    }
}

/// The local midnight that begins a day.
pub fn midnight(day: i64) -> i64 {
    day.saturating_mul(DAY)
}
