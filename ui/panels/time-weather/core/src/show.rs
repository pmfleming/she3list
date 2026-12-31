//! What the panel shows, read from the record: the rows, the facts of the page, the
//! cities by their clocks, and the sentence at the bottom. Whoever draws the panel puts
//! words and signs to it.

use crate::date::Minute;
use crate::find::Net;
use crate::model::{City, Doing, Model, Service, Tab, is};
use crate::seam::{Air, CityId, Light, Told};
use crate::sky::{
    self, Outlook, When, air_at, air_now, days, forecast, has_hours, is_likely, is_old, is_snow,
    outlook, when,
};
use crate::sun;
use crate::text::Text;

/// What the owner can want.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Wish {
    /// The page shows now.
    Now,
    /// The chosen city becomes the owner's place.
    Here,
    /// The owner's place is found once more.
    Look,
    /// The place is found by itself, or stays by hand: the other of the two.
    Automatic,
    /// The chosen place is saved.
    Save,
    /// This city is taken out of the list.
    Remove(CityId),
    /// The forecasts are read.
    Read,
}

/// Why something cannot be done now.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Why {
    /// The daemon does not answer.
    Down,
    /// Nothing is chosen, for there is nothing.
    NoCity,
    /// Nothing is chosen, for it is still being looked for.
    Looking,
    /// The forecasts are being read.
    Reading,
    /// Something is under way.
    Busy(Doing),
    /// It is now already.
    IsNow,
    /// It is not saved, so it cannot be the owner's place.
    SaveFirst,
    /// It is saved already.
    IsSaved(CityId),
    /// It is not saved, so there is nothing to remove.
    NotSaved,
    /// It is home.
    IsHome,
    /// The owner is there.
    IsHere,
    /// Perhaps the owner is there.
    PerhapsHere,
    /// The owner's place is not saved, so it cannot stay by hand.
    HereNotSaved(CityId),
    /// The place is not looked for any more.
    Paused,
    /// This city is the place, set by hand.
    IsByHand(CityId),
    /// The place is set by hand, so it is not looked for.
    ByHand,
    /// Nobody told where on earth it is.
    NoPlace(CityId),
    /// No hours are known.
    NoHours,
    /// No days are known.
    NoDays,
    /// The clocks change at this minute of the day.
    ClockChanges(u32),
    /// Nothing is known after this.
    NothingAfter(When),
}

/// What the panel says when something has happened.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub enum Word {
    /// Why something was not done.
    Why(Why),
    /// This place was saved.
    Saved(Text),
    /// This city was removed.
    Removed(Text),
    /// The owner is there; set by hand, or found.
    YouAreIn(Text, bool),
    /// This stays the place until the owner changes it.
    Stays(Text),
    /// It was looked for, and this is still the place. The sources may disagree.
    Still(Text, bool),
    /// The sources disagree, and this stays the place.
    Disagree(Text),
    /// It was not done.
    NotDone(Doing, Text),
    /// No answer came.
    NoAnswer(Doing, Text),
    /// The forecasts were read.
    Read,
    /// They were not.
    NotRead,
    /// The daemon answers again.
    Back,
    /// The daemon does not answer.
    Gone,
}

/// What stands for a place.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Tile {
    /// The owner is there.
    Here,
    /// Home.
    Home,
    /// Another saved city.
    City,
    /// It can be saved.
    Found,
}

/// The ring around it.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Ring {
    /// None.
    None,
    /// It is becoming the owner's place.
    Asked,
    /// The owner is there, and it is not saved.
    Estimate,
    /// Nobody knows whether the owner is there.
    Doubt,
}

/// A row.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct RowNow {
    /// What stands for it.
    pub tile: Tile,
    /// The ring around that.
    pub ring: Ring,
    /// The air there now. A place that is not saved has none.
    pub air: Option<Air>,
    /// The minute of the day there.
    pub time: Option<u32>,
    /// So many days ahead of where the owner is.
    pub ahead: i64,
}

/// A fact beside the large number.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Fact {
    /// It feels like this, in tenths of a degree.
    Feels(i32),
    /// The wind in km/h, if known.
    Wind(Option<u32>),
    /// Rain or snow: the chance in percent, and hundredths of a millimetre.
    Falls {
        /// Snow.
        snow: bool,
        /// How likely.
        chance: Option<u32>,
        /// How much.
        much: Option<u32>,
    },
    /// The lowest temperature of a day.
    Low(i32),
}

/// The large part at the top of the Weather tab.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Head {
    /// The temperature: now, at the moment, or the highest of the day.
    pub warm: Option<i32>,
    /// The sky.
    pub code: Option<u32>,
    /// It is light then.
    pub light: bool,
    /// Which moment, if it is not now.
    pub at: Option<When>,
    /// Which day, if it is a day.
    pub day: Option<i64>,
    /// Up to three facts, each in its own place.
    pub facts: (Option<Fact>, Option<Fact>, Option<Fact>),
    /// When it was read, if that is long ago.
    pub read: Option<Minute>,
}

/// All cities whose clocks show the same.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Lane {
    /// How far they are from UTC, in minutes.
    pub offset: i32,
    /// The cities. The first one speaks for all.
    pub cities: Vec<CityId>,
}

/// What the page is about.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Stage {
    /// Nothing is known yet.
    New,
    /// The daemon does not answer.
    Down,
    /// There are cities, or there could be.
    Cities,
}

/// The colour of the sentence at the bottom.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Colour {
    /// None.
    Plain,
    /// Something is under way.
    Busy,
    /// Something is not as it should be.
    Warn,
    /// Nothing works.
    Bad,
}

/// The sentence at the bottom.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Say {
    /// The daemon does not answer.
    Down,
    /// Nothing was told yet.
    New,
    /// Something is under way.
    Doing(Doing),
    /// The forecasts are being read.
    Reading,
    /// Nobody knows whether the owner is here.
    Doubt(CityId),
    /// The place is not looked for any more.
    Paused,
    /// There is no network for the search.
    NoNetwork,
    /// The search failed.
    NotSearched,
    /// The forecast is so many hours old.
    Old(i64),
    /// This day is held, so many days from today.
    Day(i64, i64),
    /// This moment is shown; so many minutes from now.
    Moved(When, i64),
    /// Nothing is known of the weather at this moment.
    NothingKnown(When),
    /// It is still being looked for.
    Looking,
    /// No saved city fits, and there are too few letters to look further.
    NoneFits,
    /// Nothing was found.
    NothingFound,
    /// It has no weather before it is saved.
    SaveForWeather,
    /// It is not saved.
    NotSaved,
    /// Words are looked for: how many were found.
    Found,
    /// The Time tab at rest: the clocks here change at this moment.
    Changes(Minute),
    /// The Time tab at rest: the sun does not set today (`true`), or does not rise.
    SunStays(bool),
    /// The Time tab at rest: the sun rises next (`true`), or sets.
    Sun(bool, Minute),
    /// The Time tab at rest: nothing is known of the sun.
    Clock,
    /// The Weather tab at rest.
    Outlook(Outlook),
}

/// The line at the bottom.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Bottom {
    /// What it says.
    pub say: Say,
    /// Its colour.
    pub colour: Colour,
}

impl Model {
    /// What the page is about.
    pub fn stage(&self) -> Stage {
        match self.service {
            Service::New => Stage::New,
            Service::Down => Stage::Down,
            Service::Well => Stage::Cities,
        }
    }

    /// What stands for a place.
    pub fn tile(&self, city: &City) -> Tile {
        if self.is_here(city.id) {
            Tile::Here
        } else if !city.told.saved {
            Tile::Found
        } else if city.told.home {
            Tile::Home
        } else {
            Tile::City
        }
    }

    /// The ring around it.
    pub fn ring(&self, city: &City) -> Ring {
        if let Some(errand) = &self.errand {
            if errand.doing == Doing::Setting(city.id) {
                return Ring::Asked;
            }
        }
        if self.place.doubt.is_some() && (self.is_here(city.id) || self.is_doubted(city.id)) {
            Ring::Doubt
        } else if self.is_here(city.id) && !city.told.saved {
            Ring::Estimate
        } else {
            Ring::None
        }
    }

    /// A row. It always shows now.
    pub fn row(&self, city: &City) -> RowNow {
        let now = self.minute();
        let ahead = match self.here() {
            Some(here) => self.days_ahead(&city.told, &here.told, now).unwrap_or(0),
            None => 0,
        };
        RowNow {
            tile: self.tile(city),
            ring: self.ring(city),
            air: air_now(&city.told, now),
            time: match self.local(&city.told, now) {
                Some(shown) => Some(crate::date::time_of(shown)),
                None => None,
            },
            ahead,
        }
    }

    /// The large part of the Weather tab: now, the moment that is shown, or a day.
    pub fn head(&self, city: &Told) -> Head {
        let now = self.minute();
        let shown = self.shown();
        let read = match forecast(city) {
            Some(forecast) if is_old(forecast, now) => Some(forecast.read),
            _ => None,
        };
        if let Some(day) = shown.day {
            return head_of_day(city, now, day, read);
        }
        let at = self.moment();
        let air = air_at(city, now, at);
        let mut head = Head {
            warm: None,
            code: None,
            light: false,
            at: match (shown.at, city.clock) {
                (Some(at), Some(clock)) => Some(when(clock, now, at)),
                _ => None,
            },
            day: None,
            facts: (None, None, None),
            read,
        };
        let Some(air) = air else {
            return head;
        };
        head.warm = air.warm;
        head.code = air.code;
        head.light = air.light;
        let falls = Fact::Falls {
            snow: is_snow(air.code),
            chance: air.chance,
            much: air.falls,
        };
        if shown.at.is_some() {
            let known = air.chance.is_some() || air.falls.is_some();
            head.facts = (
                None,
                Some(Fact::Wind(air.wind)),
                if known { Some(falls) } else { None },
            );
            return head;
        }
        let wet = match air.falls {
            Some(falls) => falls >= 10,
            None => false,
        };
        head.facts = (
            feels(&air),
            match air.wind {
                Some(wind) if wind >= 12 => Some(Fact::Wind(Some(wind))),
                _ => None,
            },
            if wet || is_likely(&air) {
                Some(falls)
            } else {
                None
            },
        );
        head
    }

    /// The places whose clocks can be compared, from the west to the east, and those that
    /// cannot because their clocks change before the moment that is shown.
    pub fn lanes(&self) -> (Vec<Lane>, Vec<CityId>) {
        let mut lanes: Vec<Lane> = Vec::new();
        let mut lost = Vec::new();
        let mut i = 0;
        while i < self.cities.len() {
            if let Some(city) = self.cities.get(i) {
                self.add_to_lanes(city, &mut lanes, &mut lost);
            }
            i = i.saturating_add(1);
        }
        if let Some(city) = self.this() {
            if self.is_found(city.id) {
                self.add_to_lanes(city, &mut lanes, &mut lost);
            }
        }
        (lanes, lost)
    }

    /// Puts a place among those whose clocks show the same.
    fn add_to_lanes(&self, city: &City, lanes: &mut Vec<Lane>, lost: &mut Vec<CityId>) {
        let Some(clock) = city.told.clock else {
            return;
        };
        if !sun::is_sure(clock, self.moment()) {
            lost.push(city.id);
            return;
        }
        let mut i = 0;
        while i < lanes.len() {
            if let Some(lane) = lanes.get_mut(i) {
                if lane.offset == clock.offset {
                    // The chosen one speaks. The others are in the order of the list.
                    lane.cities.push(city.id);
                    if self.is_chosen(city.id) {
                        let last = lane.cities.len().saturating_sub(1);
                        lane.cities.swap(0, last);
                    }
                    return;
                }
                if lane.offset > clock.offset {
                    break;
                }
            }
            i = i.saturating_add(1);
        }
        let mut cities = Vec::new();
        cities.push(city.id);
        lanes.insert(
            i,
            Lane {
                offset: clock.offset,
                cities,
            },
        );
    }

    /// The line at the bottom. `seen`: how many places the list shows.
    pub fn bottom(&self, seen: usize) -> Bottom {
        let line = |say, colour| Bottom { say, colour };
        match self.service {
            Service::Down if self.reading.is_none() => return line(Say::Down, Colour::Bad),
            Service::New => return line(Say::New, Colour::Plain),
            _ => {}
        }
        if let Some(errand) = &self.errand {
            return line(Say::Doing(errand.doing), Colour::Busy);
        }
        if self.reading.is_some() {
            return line(Say::Reading, Colour::Busy);
        }
        if let Some(doubt) = self.place.doubt {
            return line(Say::Doubt(doubt), Colour::Warn);
        }
        if self.place.paused {
            return line(Say::Paused, Colour::Warn);
        }
        match self.find.net {
            Net::NoNetwork => return line(Say::NoNetwork, Colour::Warn),
            Net::Failed => return line(Say::NotSearched, Colour::Warn),
            _ => {}
        }
        let now = self.minute();
        let city = if seen == 0 { None } else { self.this() };
        let Some(city) = city else {
            let say = match self.find.net {
                Net::Looking => Say::Looking,
                Net::Off => Say::NoneFits,
                _ => Say::NothingFound,
            };
            return line(say, Colour::Plain);
        };
        if let Some(forecast) = forecast(&city.told) {
            if is_old(forecast, now) {
                let age = now.saturating_sub(forecast.read);
                let hours = crate::date::split(crate::date::round(age, 60), 60).0;
                return line(Say::Old(hours), Colour::Warn);
            }
        }
        line(self.say_of(city, now), Colour::Plain)
    }

    /// The sentence about the chosen place, when nothing is wrong.
    fn say_of(&self, city: &City, now: Minute) -> Say {
        let weather = self.tab == Tab::Weather;
        if let Some(day) = self.shift.day {
            let today = match self.today(&city.told) {
                Some(today) => today,
                None => day,
            };
            return Say::Day(day, day.saturating_sub(today));
        }
        if let (Some(at), Some(clock)) = (self.shift.at, city.told.clock) {
            let words = when(clock, now, at);
            let blind = weather
                && !self.is_found(city.id)
                && forecast(&city.told).is_some()
                && air_at(&city.told, now, at).is_none();
            return if blind {
                Say::NothingKnown(words)
            } else {
                Say::Moved(words, at.saturating_sub(now))
            };
        }
        if self.is_found(city.id) {
            return if weather {
                Say::SaveForWeather
            } else {
                Say::NotSaved
            };
        }
        if !self.find.words.is_empty() {
            return Say::Found;
        }
        if weather {
            return Say::Outlook(outlook(&city.told, now));
        }
        self.say_of_the_sun(city, now)
    }

    /// The Time tab at rest.
    fn say_of_the_sun(&self, city: &City, now: Minute) -> Say {
        if let Some(clock) = city.told.clock {
            if let Some(until) = clock.until {
                if until < now.saturating_add(crate::date::DAY) {
                    return Say::Changes(until);
                }
            }
        }
        if let Some(stays) = sun::stays(&city.told, now) {
            return Say::SunStays(stays);
        }
        match sun::next(&city.told, now) {
            Some((up, at)) => Say::Sun(up, at),
            None => Say::Clock,
        }
    }

    /// Can the picture of the open tab be opened?
    pub fn can_move(&self) -> bool {
        let Some(city) = self.this() else {
            return false;
        };
        if city.told.clock.is_none() {
            return false;
        }
        match self.tab {
            Tab::Time => true,
            Tab::Weather => {
                let now = self.minute();
                has_hours(&city.told, now) || !days(&city.told, now).is_empty()
            }
        }
    }

    /// The light of the day that a city is in at a moment, as far as it is known. A day
    /// that was not told borrows that of the nearest one: from day to day it moves by a
    /// few minutes only.
    pub fn light_of(&self, city: &Told, day: i64) -> Light {
        let mut best = Light::Unknown;
        let mut far: Option<u64> = None;
        let mut i = 0;
        while i < city.sun.len() {
            if let Some(sun) = city.sun.get(i) {
                let away = sun.day.abs_diff(day);
                let nearer = match far {
                    Some(far) => away < far,
                    None => true,
                };
                if nearer && sun.light != Light::Unknown {
                    far = Some(away);
                    best = moved(sun.light, day.saturating_sub(sun.day));
                }
            }
            i = i.saturating_add(1);
        }
        best
    }

    /// Is it the one that a wish is under way for?
    pub fn is_busy_with(&self, id: CityId) -> bool {
        match &self.errand {
            Some(errand) => match errand.doing {
                Doing::Saving(of) | Doing::Removing(of) | Doing::Setting(of) => of == id,
                Doing::Holding(of) => of == id,
                Doing::Finding | Doing::Looking => is(self.place.here, id),
            },
            None => false,
        }
    }
}

/// The light of another day, so many days later.
fn moved(light: Light, days: i64) -> Light {
    match light {
        Light::Day { up, down } => {
            let by = days.saturating_mul(crate::date::DAY);
            Light::Day {
                up: up.saturating_add(by),
                down: down.saturating_add(by),
            }
        }
        other => other,
    }
}

/// How it feels, if that is worth a word.
fn feels(air: &Air) -> Option<Fact> {
    match (air.feels, air.warm) {
        (Some(feels), Some(warm)) => {
            let far = (degrees(feels) as i64).abs_diff(degrees(warm) as i64);
            if far >= 2 {
                Some(Fact::Feels(feels))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Whole degrees from tenths; the higher one of two that are as near.
pub fn degrees(tenths: i32) -> i32 {
    crate::date::split((tenths as i64).saturating_add(5), 10).0 as i32
}

/// The large part for a day.
fn head_of_day(city: &Told, now: Minute, day: i64, read: Option<Minute>) -> Head {
    let days = sky::days(city, now);
    let mut head = Head {
        warm: None,
        code: None,
        light: true,
        at: None,
        day: Some(day),
        facts: (None, None, None),
        read,
    };
    let mut i = 0;
    while i < days.len() {
        if let Some(one) = days.get(i) {
            if one.day == day {
                head.warm = one.high;
                head.code = one.code;
                head.facts = (
                    match one.low {
                        Some(low) => Some(Fact::Low(low)),
                        None => None,
                    },
                    None,
                    match one.chance {
                        Some(chance) => Some(Fact::Falls {
                            snow: is_snow(one.code),
                            chance: Some(chance),
                            much: None,
                        }),
                        None => None,
                    },
                );
            }
        }
        i = i.saturating_add(1);
    }
    head
}
