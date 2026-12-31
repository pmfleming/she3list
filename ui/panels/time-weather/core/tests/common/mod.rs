//! Cities and weather for the tests, all of them made up.

#![allow(dead_code)]

use time_weather_core::date::{DAY, HOUR, MINUTE_MS, Minute, day_of, local, moment};
use time_weather_core::model::Model;
use time_weather_core::news::Turn;
use time_weather_core::seam::*;
use time_weather_core::text::Text;

/// Wednesday, the third of June 2026, 09:20 UTC.
pub const START: Minute = 20_607 * DAY + 9 * HOUR + 20;

pub fn text(words: &str) -> Text {
    words.chars().map(u32::from).collect()
}

pub fn string(text: &Text) -> String {
    text.iter().filter_map(|c| char::from_u32(*c)).collect()
}

/// The start of a minute.
pub fn at(minute: Minute) -> Now {
    Now {
        ms: 1_000_000 + ((minute - START) * MINUTE_MS) as u64,
        utc: minute * MINUTE_MS,
    }
}

/// So many milliseconds after the start.
pub fn after(ms: u64) -> Now {
    Now {
        ms: 1_000_000 + ms,
        utc: START * MINUTE_MS + ms as i64,
    }
}

pub fn air(warm: i32, code: u32) -> Air {
    Air {
        warm: Some(warm),
        feels: Some(warm),
        code: Some(code),
        light: true,
        chance: Some(0),
        falls: Some(0),
        wind: Some(8),
    }
}

pub fn wet(code: u32, falls: u32) -> Air {
    Air {
        chance: Some(80),
        falls: Some(falls),
        ..air(120, code)
    }
}

/// A forecast that was read at a moment: these hours from the one that has begun on, and
/// seven days.
pub fn forecast(read: Minute, offset: i32, now: Air, hours: &[Air]) -> Forecast {
    let shown = local(read, offset);
    let first = moment(shown - shown.rem_euclid(HOUR), offset);
    Forecast {
        read,
        now: Some(now),
        hours: (0..)
            .zip(hours)
            .map(|(i, air)| Hour {
                at: first + i * HOUR,
                air: *air,
            })
            .collect(),
        days: (0..7)
            .map(|i| Day {
                day: day_of(shown) + i,
                high: Some(180 + i as i32),
                low: Some(90),
                code: Some(2),
                chance: Some(20),
            })
            .collect(),
    }
}

/// A saved city whose sun rises at six and sets at nine in the evening.
pub fn city(name: &str, offset: i32) -> Told {
    let today = day_of(local(START, offset));
    Told {
        key: text(&format!("key {name}")),
        place: text(&format!("on earth {name}")),
        name: text(name),
        sorted: text(&name.to_lowercase()),
        region: text("Somewhere"),
        country: text("Elsewhere"),
        zone: text("Made/Up"),
        short: text("MU"),
        clock: Some(Clock {
            offset,
            until: None,
        }),
        home: false,
        saved: true,
        sun: (0..7)
            .map(|i| SunDay {
                day: today + i,
                light: Light::Day {
                    up: moment((today + i) * DAY + 6 * HOUR, offset),
                    down: moment((today + i) * DAY + 21 * HOUR, offset),
                },
            })
            .collect(),
        sky: Sky::Read(forecast(START - 5, offset, air(150, 2), &[air(150, 2); 24])),
    }
}

/// A place as a search finds it.
pub fn found(name: &str, offset: i32) -> Told {
    Told {
        saved: false,
        sun: Vec::new(),
        sky: Sky::None,
        key: text(&format!("found {name}")),
        ..city(name, offset)
    }
}

pub fn whereabouts(name: &str) -> Whereabouts {
    Whereabouts {
        here: Some(text(&format!("key {name}"))),
        by_hand: false,
        paused: false,
        doubt: None,
        disagree: false,
    }
}

/// Four cities: the owner is in Oslo, home is Lima.
pub fn four() -> Vec<Told> {
    let mut home = city("Lima", -300);
    home.home = true;
    vec![
        city("Tokyo", 540),
        home,
        city("Oslo", 120),
        city("Accra", 0),
    ]
}

pub fn told(cities: Vec<Told>, place: Whereabouts) -> News {
    News::Told { cities, place }
}

/// A panel that has heard of the four, and is open.
pub fn panel() -> Model {
    let mut m = Model::new(at(START));
    m.hear(at(START), &told(four(), whereabouts("Oslo")));
    m.open(at(START));
    m
}

pub fn id_of(m: &Model, name: &str) -> CityId {
    let all = m.cities.iter().chain(&m.found);
    let mut all = all.filter(|city| city.told.name == text(name));
    all.next().expect("a city with this name").id
}

pub fn choose(m: &mut Model, name: &str) {
    let id = id_of(m, name);
    m.choose(id);
}

pub fn names(m: &Model) -> Vec<String> {
    let names = m.cities.iter().map(|city| string(&city.told.name));
    names.collect()
}

pub fn chosen(m: &Model) -> String {
    string(&m.this().expect("a chosen city").told.name)
}

/// What a clock shows, as 930 for half past nine.
pub fn clock(m: &Model, name: &str, at: Minute) -> Option<i64> {
    let city = m.city(id_of(m, name)).expect("the city");
    let shown = m.local(&city.told, at)?.rem_euclid(DAY);
    Some(shown / 60 * 100 + shown % 60)
}

/// The number of the only request.
pub fn number(turn: &Turn) -> u32 {
    let [ask] = &turn.asks[..] else {
        panic!("one request, not {:?}", turn.asks);
    };
    ask.number
}

pub fn answer(ask: u32, reply: Reply) -> News {
    News::Answer { ask, reply }
}
