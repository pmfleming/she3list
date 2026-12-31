//! What a forecast says about a moment, about the hours and days to come, and in one
//! sentence. A value that was not told stays `None` all the way.

use crate::date::{DAY, HOUR, Minute, day_of, floor, local, moment, round, split};
use crate::seam::{Air, Clock, Day, Forecast, Sky, Told};
use crate::sun::is_sure;

/// A reading that is older than this many minutes is history.
pub const OLD: i64 = 360;
/// So many days are shown.
pub const DAYS: usize = 7;
/// Rain is worth a word from this chance on, in percent.
pub const LIKELY: u32 = 40;
/// So much rain in an hour is much, in hundredths of a millimetre.
const MUCH: u32 = 100;

/// The sky in one word.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Weather {
    /// Not known.
    Unknown,
    /// No clouds.
    Clear,
    /// Hardly any.
    MostlyClear,
    /// Some.
    PartlyCloudy,
    /// Nothing but clouds.
    Overcast,
    /// Fog.
    Fog,
    /// Light rain.
    Drizzle,
    /// Rain.
    Rain,
    /// Rain that comes and goes.
    Showers,
    /// Snow.
    Snow,
    /// Snow that comes and goes.
    SnowShowers,
    /// A thunderstorm.
    Storm,
}

/// The word for a number of the World Meteorological Organization.
pub fn weather(code: Option<u32>) -> Weather {
    match code {
        None => Weather::Unknown,
        Some(0) => Weather::Clear,
        Some(1) => Weather::MostlyClear,
        Some(2) => Weather::PartlyCloudy,
        Some(3) => Weather::Overcast,
        Some(code) => {
            if code < 50 {
                Weather::Fog
            } else if code < 60 {
                Weather::Drizzle
            } else if code < 70 {
                Weather::Rain
            } else if code < 80 {
                Weather::Snow
            } else if code < 83 {
                Weather::Showers
            } else if code < 90 {
                Weather::SnowShowers
            } else {
                Weather::Storm
            }
        }
    }
}

/// Does snow fall?
pub fn is_snow(code: Option<u32>) -> bool {
    matches!(weather(code), Weather::Snow | Weather::SnowShowers)
}

/// Does anything fall?
pub fn is_wet(air: &Air) -> bool {
    let falls = match air.falls {
        Some(falls) => falls > 0,
        None => false,
    };
    let says = match air.code {
        Some(code) => code > 50,
        None => false,
    };
    falls || says
}

/// Is it dry, and likely to be?
fn is_dry(air: &Air) -> bool {
    !is_wet(air) && !is_likely(air)
}

/// Is rain likely?
pub(crate) fn is_likely(air: &Air) -> bool {
    match air.chance {
        Some(chance) => chance >= LIKELY,
        None => false,
    }
}

/// Is anything known of it?
pub fn is_known(air: &Air) -> bool {
    air.warm.is_some()
        || air.code.is_some()
        || air.chance.is_some()
        || air.falls.is_some()
        || air.wind.is_some()
}

/// What is known of the weather in a city.
pub fn forecast(city: &Told) -> Option<&Forecast> {
    match &city.sky {
        Sky::Read(forecast) => Some(forecast),
        _ => None,
    }
}

/// Is it history?
pub fn is_old(forecast: &Forecast, now: Minute) -> bool {
    now.saturating_sub(forecast.read) > OLD
}

/// The hour that a moment lies in, if anything is known of it.
fn hour(forecast: &Forecast, at: Minute) -> Option<Air> {
    let mut i = 0;
    while i < forecast.hours.len() {
        if let Some(hour) = forecast.hours.get(i) {
            if hour.at <= at && at < hour.at.saturating_add(HOUR) && is_known(&hour.air) {
                return Some(hour.air);
            }
        }
        i = i.saturating_add(1);
    }
    None
}

/// The air now: what was measured, or what was foretold for this hour if that is long
/// ago.
pub fn air_now(city: &Told, now: Minute) -> Option<Air> {
    let Some(forecast) = forecast(city) else {
        return None;
    };
    if !is_old(forecast, now) {
        if let Some(air) = forecast.now {
            return Some(air);
        }
    }
    hour(forecast, now)
}

/// When the hour begins that a moment lies in, by the clock of the city.
pub fn hour_begins(clock: Clock, at: Minute) -> Minute {
    moment(floor(local(at, clock.offset), HOUR), clock.offset)
}

/// When the next hour begins.
pub fn next_hour(clock: Clock, at: Minute) -> Minute {
    hour_begins(clock, at).saturating_add(HOUR)
}

/// The air at a moment. In the hour that has begun it is that of now.
pub fn air_at(city: &Told, now: Minute, at: Minute) -> Option<Air> {
    let Some(clock) = city.clock else {
        return None;
    };
    if hour_begins(clock, at) == hour_begins(clock, now) {
        return air_now(city, now);
    }
    match forecast(city) {
        Some(forecast) => hour(forecast, at),
        None => None,
    }
}

/// The end of the last hour of which anything is known.
pub fn end(city: &Told) -> Option<Minute> {
    let Some(forecast) = forecast(city) else {
        return None;
    };
    let mut end = None;
    let mut i = 0;
    while i < forecast.hours.len() {
        if let Some(hour) = forecast.hours.get(i) {
            let ends = hour.at.saturating_add(HOUR);
            let later = match end {
                Some(end) => ends > end,
                None => true,
            };
            if later && is_known(&hour.air) {
                end = Some(ends);
            }
        }
        i = i.saturating_add(1);
    }
    end
}

/// Is anything known of the hours to come?
pub fn has_hours(city: &Told, now: Minute) -> bool {
    match end(city) {
        Some(end) => end > now && city.clock.is_some(),
        None => false,
    }
}

/// The beginning of the last hour that can be shown: the last known one, but none in
/// which the clock changes.
pub fn last_hour(city: &Told) -> Option<Minute> {
    match (city.clock, end(city)) {
        (Some(clock), Some(end)) => {
            let last = end.saturating_sub(HOUR);
            match clock.until {
                Some(until) => {
                    let sure = hour_begins(clock, until.saturating_sub(1));
                    Some(if sure < last { sure } else { last })
                }
                None => Some(last),
            }
        }
        _ => None,
    }
}

/// A day of which nothing is known.
fn nothing(day: i64) -> Day {
    Day {
        day,
        high: None,
        low: None,
        code: None,
        chance: None,
    }
}

/// Seven days from today on. Those that were not told are there too, with nothing in
/// them. None at all if no day was told.
pub fn days(city: &Told, now: Minute) -> Vec<Day> {
    let mut out = Vec::new();
    let (Some(clock), Some(forecast)) = (city.clock, forecast(city)) else {
        return out;
    };
    if forecast.days.is_empty() {
        return out;
    }
    let mut day = day_of(local(now, clock.offset));
    while out.len() < DAYS {
        let mut found = nothing(day);
        let mut i = 0;
        while i < forecast.days.len() {
            if let Some(told) = forecast.days.get(i) {
                if told.day == day {
                    found = *told;
                }
            }
            i = i.saturating_add(1);
        }
        out.push(found);
        day = day.saturating_add(1);
    }
    out
}

/// A piece of the time to come, no longer than an hour.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Span {
    /// Its first minute.
    pub from: Minute,
    /// The minute after its last.
    pub to: Minute,
    /// The air in it, if anything is known.
    pub air: Option<Air>,
}

/// The next 24 hours, as far as anything is known: the rest of this hour, and then hour
/// by hour.
pub fn spans(city: &Told, now: Minute) -> Vec<Span> {
    let mut out = Vec::new();
    let (Some(clock), Some(end)) = (city.clock, end(city)) else {
        return out;
    };
    let day = now.saturating_add(DAY);
    let end = if end < day { end } else { day };
    let mut at = now;
    // One more than 24, for the rest of this hour.
    while at < end && out.len() <= 24 {
        let to = next_hour(clock, at);
        out.push(Span {
            from: at,
            to,
            air: air_at(city, now, at),
        });
        at = to;
    }
    out
}

/// A temperature at a moment.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Mark {
    /// When.
    pub at: Minute,
    /// Tenths of a degree.
    pub warm: i32,
}

/// The temperatures to draw a line through, one list for each piece without a gap. It
/// begins now, and ends with the last known hour. A list has at least two.
pub fn line(city: &Told, now: Minute) -> Vec<Vec<Mark>> {
    let mut out: Vec<Vec<Mark>> = Vec::new();
    let mut piece: Vec<Mark> = Vec::new();
    let spans = spans(city, now);
    let mut i = 0;
    while i < spans.len() {
        if let Some(span) = spans.get(i) {
            let warm = match span.air {
                Some(air) => air.warm,
                None => None,
            };
            if let Some(warm) = warm {
                piece.push(Mark {
                    at: span.from,
                    warm,
                });
                let mut goes_on = false;
                if let Some(next) = spans.get(i.saturating_add(1)) {
                    if let Some(air) = next.air {
                        goes_on = air.warm.is_some();
                    }
                }
                if !goes_on {
                    // It holds until its hour is over.
                    piece.push(Mark { at: span.to, warm });
                    out.push(piece);
                    piece = Vec::new();
                }
            }
        }
        i = i.saturating_add(1);
    }
    out
}

/// A moment in words: the weekday if it is not today, and the time if the clock still
/// holds then. Both `None` means "later".
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct When {
    /// The day there, counted from 1970, unless it is today.
    pub day: Option<i64>,
    /// The minute of the day.
    pub time: Option<u32>,
}

/// A moment in the words of a city.
pub fn when(clock: Clock, now: Minute, at: Minute) -> When {
    let shown = local(at, clock.offset);
    let day = day_of(shown);
    When {
        day: if day == day_of(local(now, clock.offset)) {
            None
        } else {
            Some(day)
        },
        time: if is_sure(clock, at) {
            Some(split(shown, DAY).1 as u32)
        } else {
            None
        },
    }
}

/// What comes down now and then.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Falls {
    /// Light rain.
    Drizzle,
    /// Rain.
    Rain,
    /// Snow.
    Snow,
}

/// What the hours to come mean.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Outlook {
    /// The first forecast is being read.
    Reading,
    /// None could be read yet.
    NoForecastYet,
    /// Neither hours nor days are known.
    NoForecast,
    /// No hour to come is known.
    NoHours,
    /// Of so many hours and days not everything is known.
    Partly {
        /// Hours.
        hours: usize,
        /// Days.
        days: usize,
    },
    /// The most falls then.
    Most {
        /// Snow, not rain.
        snow: bool,
        /// When.
        at: When,
        /// Hundredths of a millimetre.
        falls: u32,
    },
    /// It will be dry for all of these hours.
    DryFor(i64),
    /// Rain or snow in all of these hours.
    WetFor(i64),
    /// It is wet, and it may go on for all of these hours.
    PerhapsFor(i64),
    /// It is wet now and dry from then on.
    DryFrom(When),
    /// It is wet now, dry then, and later perhaps not.
    DryBetween(When, When),
    /// It comes and goes.
    OnAndOff(Falls),
    /// It is wet, and rain stays likely.
    GoesOn,
    /// It is dry now; rain is likely from then on.
    PerhapsFrom(When),
    /// It is dry now, and this begins then.
    From(Weather, When),
}

/// The first hour from `i` on that is dry (`true`), or is not.
fn first(hours: &[(Minute, Air)], from: usize, dry: bool) -> Option<usize> {
    let mut i = from;
    while i < hours.len() {
        if let Some((_, air)) = hours.get(i) {
            if is_dry(air) == dry {
                return Some(i);
            }
        }
        i = i.saturating_add(1);
    }
    None
}

/// The first hour in which something falls.
fn first_wet(hours: &[(Minute, Air)]) -> Option<usize> {
    let mut i = 0;
    while i < hours.len() {
        if let Some((_, air)) = hours.get(i) {
            if is_wet(air) {
                return Some(i);
            }
        }
        i = i.saturating_add(1);
    }
    None
}

/// Does something fall in every hour?
fn all_wet(hours: &[(Minute, Air)]) -> bool {
    let mut i = 0;
    while i < hours.len() {
        if let Some((_, air)) = hours.get(i) {
            if !is_wet(air) {
                return false;
            }
        }
        i = i.saturating_add(1);
    }
    true
}

/// Is the first number higher? One that is not known is below all others.
fn is_above(a: Option<u32>, b: Option<u32>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a > b,
        (Some(_), None) => true,
        _ => false,
    }
}

/// The hour in which the most falls; of two the one that is more likely.
fn most(hours: &[(Minute, Air)]) -> Option<(Minute, Air)> {
    let mut best: Option<(Minute, Air)> = None;
    let mut i = 0;
    while i < hours.len() {
        if let Some((at, air)) = hours.get(i) {
            let more = match best {
                Some((_, b)) => {
                    is_above(air.falls, b.falls)
                        || (air.falls == b.falls && is_above(air.chance, b.chance))
                }
                None => true,
            };
            if more {
                best = Some((*at, *air));
            }
        }
        i = i.saturating_add(1);
    }
    best
}

/// What falls when it is at its worst.
fn worst(hours: &[(Minute, Air)]) -> Falls {
    let mut top: Option<u32> = None;
    let mut i = 0;
    while i < hours.len() {
        if let Some((_, air)) = hours.get(i) {
            if is_wet(air) && is_above(air.code, top) {
                top = air.code;
            }
        }
        i = i.saturating_add(1);
    }
    if is_snow(top) {
        return Falls::Snow;
    }
    match top {
        Some(code) if code >= 60 => Falls::Rain,
        _ => Falls::Drizzle,
    }
}

/// What the hours to come mean for someone who wants to go out.
pub fn outlook(city: &Told, now: Minute) -> Outlook {
    let (forecast, clock) = match (&city.sky, city.clock) {
        (Sky::Waiting, _) => return Outlook::Reading,
        (Sky::Read(forecast), Some(clock)) => (forecast, clock),
        _ => return Outlook::NoForecastYet,
    };
    let days = days(city, now);
    let end = match end(city) {
        Some(end) if end > now => end,
        _ => {
            return if days.is_empty() {
                Outlook::NoForecast
            } else {
                Outlook::NoHours
            };
        }
    };
    let mut hours: Vec<(Minute, Air)> = Vec::new();
    let mut unknown: usize = 0;
    let mut at = next_hour(clock, now);
    // The daemon tells no more than a day; more is not worth a sentence either.
    let day = now.saturating_add(DAY);
    while at < end && at < day {
        let mut whole = false;
        if let Some(air) = hour(forecast, at) {
            if air.code.is_some() && air.warm.is_some() && air.falls.is_some() {
                whole = true;
                hours.push((at, air));
            }
        }
        if !whole {
            unknown = unknown.saturating_add(1);
        }
        at = at.saturating_add(HOUR);
    }
    let mut unknown_days: usize = 0;
    if !is_old(forecast, now) {
        let mut i = 0;
        while i < days.len() {
            if let Some(day) = days.get(i) {
                if day.high.is_none() || day.low.is_none() || day.code.is_none() {
                    unknown_days = unknown_days.saturating_add(1);
                }
            }
            i = i.saturating_add(1);
        }
    }
    if unknown > 0 || unknown_days > 0 {
        return Outlook::Partly {
            hours: unknown,
            days: unknown_days,
        };
    }
    let long = split(round(end.saturating_sub(now), HOUR), HOUR).0;
    match air_now(city, now) {
        Some(air) if is_wet(&air) => from_wet(clock, now, &hours, long),
        _ => from_dry(clock, now, &hours, long),
    }
}

/// The hour with the most, if it is much.
fn much(clock: Clock, now: Minute, hours: &[(Minute, Air)]) -> Option<Outlook> {
    match most(hours) {
        Some((at, air)) => match air.falls {
            Some(falls) if falls >= MUCH => Some(Outlook::Most {
                snow: is_snow(air.code),
                at: when(clock, now, at),
                falls,
            }),
            _ => None,
        },
        None => None,
    }
}

/// The words for the hour at a place of the list.
fn when_at(clock: Clock, now: Minute, hours: &[(Minute, Air)], i: usize) -> When {
    match hours.get(i) {
        Some((at, _)) => when(clock, now, *at),
        None => When {
            day: None,
            time: None,
        },
    }
}

/// It is dry now.
fn from_dry(clock: Clock, now: Minute, hours: &[(Minute, Air)], long: i64) -> Outlook {
    if hours.is_empty() {
        return Outlook::NoHours;
    }
    if let Some(much) = much(clock, now, hours) {
        return much;
    }
    if let Some(i) = first_wet(hours) {
        if let Some((_, air)) = hours.get(i) {
            let mut what = weather(air.code);
            if let Some(code) = air.code {
                // Something falls although the sky does not say so.
                if code <= 50 {
                    what = Weather::Drizzle;
                }
            }
            return Outlook::From(what, when_at(clock, now, hours, i));
        }
    }
    match first(hours, 0, false) {
        Some(i) => Outlook::PerhapsFrom(when_at(clock, now, hours, i)),
        None => Outlook::DryFor(long),
    }
}

/// It is wet now.
fn from_wet(clock: Clock, now: Minute, hours: &[(Minute, Air)], long: i64) -> Outlook {
    if hours.is_empty() {
        return Outlook::NoHours;
    }
    if let Some(much) = much(clock, now, hours) {
        return much;
    }
    if all_wet(hours) {
        return Outlook::WetFor(long);
    }
    let wet = first_wet(hours).is_some();
    let Some(dry) = first(hours, 0, true) else {
        return if wet {
            Outlook::OnAndOff(worst(hours))
        } else {
            Outlook::PerhapsFor(long)
        };
    };
    let Some(again) = first(hours, dry, false) else {
        return Outlook::DryFrom(when_at(clock, now, hours, dry));
    };
    let from = when_at(clock, now, hours, dry);
    let to = when_at(clock, now, hours, again);
    // Two dry hours between two showers are no reason to go out.
    if again.saturating_sub(dry) >= 3 && to.time.is_some() {
        return Outlook::DryBetween(from, to);
    }
    if wet {
        Outlook::OnAndOff(worst(hours))
    } else {
        Outlook::GoesOn
    }
}
