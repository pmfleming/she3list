//! The promises of `../../SPECS.md`, section 4, one test for each.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod common;

use common::*;
use time_weather_core::date::{DAY, Date, HOUR, date, local, time_of};
use time_weather_core::find::{GAP_MS, Net, REST_MS};
use time_weather_core::model::{ANSWER_MS, Doing, Model, SHOW_MS, Tab};
use time_weather_core::seam::*;
use time_weather_core::shift::{Bad, Hit, MoveKey, REACH};
use time_weather_core::show::{Colour, Fact, Ring, Say, Tile, Why, Wish, Word, degrees};
use time_weather_core::sky::{Falls, Outlook, Weather, When, line, outlook, weather};

fn along(on: bool) -> MoveKey {
    MoveKey::Along { on, far: false }
}

fn typed(m: &mut Model, digits: &str) {
    for digit in digits.chars() {
        m.move_key(match digit.to_digit(10) {
            Some(digit) => MoveKey::Digit(digit),
            None => MoveKey::Colon,
        });
    }
}

/// What the clocks of the chosen city show at the moved time.
fn moved(m: &Model) -> Option<u32> {
    let city = m.this().unwrap();
    m.shift
        .at
        .map(|at| time_of(m.local(&city.told, at).unwrap()))
}

// ---- Clocks and dates ----

/// `time.clock.minute`
#[test]
fn a_clock_shows_the_minute_plus_its_offset() {
    let m = panel();
    assert_eq!(clock(&m, "Oslo", START), Some(1120));
    assert_eq!(clock(&m, "Lima", START), Some(420));
    assert_eq!(clock(&m, "Tokyo", START), Some(1820));
    let late = at(START + 6 * HOUR);
    let mut m = m;
    m.pass(late);
    let tokyo = m.city(id_of(&m, "Tokyo")).unwrap();
    assert_eq!(m.row(tokyo).time, Some(20));
    assert_eq!(m.row(tokyo).ahead, 1, "it is tomorrow there");
}

/// `time.clock.wake`
#[test]
fn it_wakes_when_the_minute_changes() {
    let mut m = panel();
    m.pass(after(12_345));
    assert_eq!(m.due(), Some(1_000_000 + 60_000));
    m.pass(after(60_000));
    assert_eq!(m.minute(), START + 1);
    // The clock on the wall was set back by half a minute.
    m.pass(Now {
        ms: 2_000_000,
        utc: START * 60_000 + 30_000,
    });
    assert_eq!(m.minute(), START);
    assert_eq!(m.due(), Some(2_030_000));
}

/// `time.clock.sure`
#[test]
fn a_clock_that_changes_is_not_guessed() {
    let mut m = Model::new(at(START));
    let mut cities = four();
    let until = START + 5 * HOUR;
    cities[2].clock = Some(Clock {
        offset: 120,
        until: Some(until),
    });
    m.hear(at(START), &told(cities, whereabouts("Oslo")));
    m.open(at(START));
    assert_eq!(clock(&m, "Oslo", until - 1), Some(1619));
    assert_eq!(clock(&m, "Oslo", until), None);
    assert_eq!(m.bottom(4).say, Say::Changes(until));
    // It cannot be moved past the change there, and elsewhere it is left out.
    m.move_key(MoveKey::Last);
    assert_eq!(m.shift.at, Some(until - 1));
    choose(&mut m, "Accra");
    m.move_key(MoveKey::Last);
    let (lanes, lost) = m.lanes();
    assert_eq!(lost, vec![id_of(&m, "Oslo")]);
    assert_eq!(lanes.len(), 3);
    choose(&mut m, "Oslo");
    assert_eq!(m.shift.at, None);
}

/// `time.date.right`
#[test]
fn dates_are_right() {
    let day = |year, month, day, weekday| Date {
        year,
        month,
        day,
        weekday,
    };
    assert_eq!(date(0), day(1970, 1, 1, 4));
    assert_eq!(date(-1), day(1969, 12, 31, 3));
    assert_eq!(date(19_782), day(2024, 2, 29, 4));
    assert_eq!(date(20_607), day(2026, 6, 3, 3));
    assert_eq!(date(47_540), day(2100, 2, 28, 0));
    assert_eq!(date(47_541), day(2100, 3, 1, 1));
}

// ---- Moving the time ----

/// `time.move.range`
#[test]
fn the_time_moves_ahead_only_and_by_a_day_at_most() {
    let mut m = panel();
    assert_eq!(m.move_key(along(false)), Some(Word::Why(Why::IsNow)));
    m.move_key(along(true));
    assert_eq!(moved(&m), Some(11 * 60 + 30));
    m.move_key(MoveKey::Along {
        on: true,
        far: true,
    });
    assert_eq!(moved(&m), Some(12 * 60));
    m.move_key(MoveKey::Up);
    assert_eq!(moved(&m), Some(13 * 60));
    m.move_key(MoveKey::Last);
    assert_eq!(m.shift.at, Some(START + REACH));
    m.move_key(MoveKey::First);
    assert_eq!(m.shift.at, None);
}

/// `time.move.enter`
#[test]
fn only_enter_keeps_a_moved_time() {
    let mut m = panel();
    m.take();
    m.move_key(MoveKey::Up);
    m.keep();
    let kept = m.shift.at;
    assert!(kept.is_some());
    m.take();
    m.move_key(MoveKey::Up);
    m.give_back();
    assert_eq!(m.shift.at, kept);
    m.grab();
    m.roll(-45);
    assert_ne!(m.shift.at, kept);
    m.let_go(None);
    assert_eq!(m.shift.at, kept);
    m.wish(at(START), Wish::Now);
    assert_eq!(m.shift.at, None);
}

/// `time.move.same`
#[test]
fn the_moved_time_is_one_moment_everywhere() {
    let mut m = panel();
    typed(&mut m, "1500");
    let moment = m.shift.at;
    assert_eq!(clock(&m, "Oslo", moment.unwrap()), Some(1500));
    m.open_tab(Tab::Weather);
    assert_eq!(m.shift.at, moment);
    choose(&mut m, "Tokyo");
    assert_eq!(m.shift.at, moment);
    assert_eq!(moved(&m), Some(22 * 60));
}

/// `time.move.passes`
#[test]
fn a_moved_time_that_is_reached_is_now() {
    let mut m = panel();
    m.move_key(along(true));
    m.pass(at(START + 9));
    assert!(m.shift.at.is_some());
    m.pass(at(START + 10));
    assert_eq!(m.shift.at, None);
}

/// `time.move.typed`
#[test]
fn digits_lead_to_the_next_time_that_it_is_so_late() {
    let mut m = panel();
    let mut after = |digits: &str| {
        m.move_key(MoveKey::First);
        typed(&mut m, digits);
        (moved(&m), m.typed.bad)
    };
    assert_eq!(after("9"), (Some(540), None));
    assert_eq!(after("15"), (Some(900), None));
    assert_eq!(after("930"), (Some(570), None));
    assert_eq!(after("123"), (Some(750), None));
    assert_eq!(after("9:45"), (Some(585), None));
    assert_eq!(after("1545"), (Some(945), None));
    assert_eq!(
        after("15457"),
        (Some(420), None),
        "a fifth digit begins anew"
    );
    // Eleven is tomorrow; twenty past is now, so it stays there.
    assert_eq!(after("1120"), (Some(660), Some(Bad::IsNow(680))));
    assert_eq!(after("77").1, Some(Bad::NoTime));
    // It has been eleven today, so this is tomorrow.
    typed(&mut m, "00");
    m.move_key(MoveKey::First);
    typed(&mut m, "11");
    assert_eq!(m.shift.at, Some(START - 20 + DAY));
    for _ in 0..2 {
        m.move_key(MoveKey::Back);
    }
    assert_eq!(m.shift.at, None, "what was there before the first digit");
}

/// `time.day.still`
#[test]
fn a_held_day_moves_no_time() {
    let mut m = panel();
    m.open_tab(Tab::Weather);
    let today = 20_607;
    m.move_key(MoveKey::Down);
    m.move_key(along(true));
    assert_eq!((m.shift.at, m.shift.day), (None, Some(today + 1)));
    assert_eq!(m.moment(), START);
    m.move_key(MoveKey::Last);
    assert_eq!(m.shift.day, Some(today + 6));
    m.open_tab(Tab::Time);
    assert_eq!(m.shift.day, None);
}

#[test]
fn a_press_on_an_hour_holds_it_and_the_pointer_only_shows_it() {
    let mut m = panel();
    m.open_tab(Tab::Weather);
    let hour = START - 20 + 3 * HOUR;
    m.point(Some(Hit::Moment(hour + 33)));
    assert_eq!(m.shown().at, Some(hour));
    assert_eq!(m.shift.at, None);
    m.point(None);
    assert_eq!(m.shown().at, None);
    m.grab();
    m.let_go(Some(Hit::Moment(hour + 5)));
    assert_eq!(m.shift.at, Some(hour));
    m.grab();
    m.let_go(Some(Hit::Day(20_609)));
    assert_eq!((m.shift.at, m.shift.day), (Some(hour), Some(20_609)));
    m.grab();
    m.let_go(Some(Hit::Day(20_609)));
    assert_eq!(m.shift.day, None, "the same day again lets go of it");
    m.grab();
    m.drag_to(Some(Hit::Moment(hour + HOUR)));
    assert_eq!(m.shift.at, Some(hour + HOUR));
    m.let_go(Some(Hit::Moment(hour + HOUR)));
    assert_eq!(m.shift.at, Some(hour));
}

// ---- The list ----

/// `time.list.now`
#[test]
fn the_list_shows_now_while_the_time_is_moved() {
    let mut m = panel();
    let rows = |m: &Model| -> Vec<_> { m.cities.iter().map(|city| m.row(city)).collect() };
    let before = rows(&m);
    m.move_key(MoveKey::Last);
    assert_eq!(rows(&m), before);
}

/// `time.list.once`
#[test]
fn every_city_has_one_row() {
    let mut m = panel();
    let mut cities = four();
    cities.extend(four());
    let before: Vec<_> = m.cities.iter().map(|city| city.id).collect();
    m.hear(at(START), &told(cities, whereabouts("Oslo")));
    let after: Vec<_> = m.cities.iter().map(|city| city.id).collect();
    assert_eq!(before, after);
}

/// `time.list.order`
#[test]
fn here_comes_first_then_home_then_the_others_by_name() {
    let mut m = panel();
    assert_eq!(names(&m), ["Oslo", "Lima", "Accra", "Tokyo"]);
    m.hear(at(START), &told(four(), whereabouts("Tokyo")));
    assert_eq!(names(&m), ["Tokyo", "Lima", "Accra", "Oslo"]);
}

/// `time.list.chosen`
#[test]
fn somebody_is_chosen_if_there_is_anybody() {
    let mut m = panel();
    assert_eq!(chosen(&m), "Oslo");
    choose(&mut m, "Accra");
    let without: Vec<_> = (four().into_iter())
        .filter(|city| city.name != text("Accra"))
        .collect();
    m.hear(at(START), &told(without, whereabouts("Oslo")));
    assert_eq!(chosen(&m), "Tokyo", "the one that stands in its place");
    m.hear(at(START), &told(Vec::new(), whereabouts("Oslo")));
    assert_eq!(m.chosen, None);
}

#[test]
fn a_tile_says_what_a_city_is_to_the_owner() {
    let mut m = panel();
    let tile = |m: &Model, name| {
        let city = m.city(id_of(m, name)).unwrap();
        (m.tile(city), m.ring(city))
    };
    assert_eq!(tile(&m, "Oslo"), (Tile::Here, Ring::None));
    assert_eq!(tile(&m, "Lima"), (Tile::Home, Ring::None));
    assert_eq!(tile(&m, "Accra"), (Tile::City, Ring::None));
    choose(&mut m, "Accra");
    m.wish(at(START), Wish::Here);
    assert_eq!(tile(&m, "Accra"), (Tile::City, Ring::Asked));
    let mut place = whereabouts("Oslo");
    place.doubt = place.here.replace(text("key Tokyo"));
    let mut m = panel();
    m.hear(at(START), &told(four(), place));
    assert_eq!(tile(&m, "Oslo"), (Tile::City, Ring::Doubt));
    assert_eq!(tile(&m, "Tokyo"), (Tile::Here, Ring::Doubt));
    let mut cities = four();
    cities.push(Told {
        key: text("here"),
        saved: false,
        ..city("Cairo", 120)
    });
    let mut place = whereabouts("Oslo");
    place.here = Some(text("here"));
    m.hear(at(START), &told(cities, place));
    assert_eq!(tile(&m, "Cairo"), (Tile::Here, Ring::Estimate));
}

// ---- The search ----

/// Looks for words and lets the search of the world begin. Gives its number.
fn look_for(m: &mut Model, words: &str, now: u64) -> u32 {
    m.pass(after(now));
    m.search(&text(words));
    number(&m.pass(after(now + REST_MS + GAP_MS)))
}

fn catch(ask: u32, names: &[&str]) -> News {
    News::Found {
        ask,
        catch: Catch::Places(names.iter().map(|name| found(name, 60)).collect()),
    }
}

/// `time.find.gap`
#[test]
fn searches_come_one_at_a_time_and_not_too_soon() {
    let mut m = panel();
    m.search(&text("p"));
    assert!(
        m.pass(after(5000)).asks.is_empty(),
        "one letter is not enough"
    );
    m.search(&text("pr"));
    assert!(m.pass(after(5000 + REST_MS - 1)).asks.is_empty());
    let ask = number(&m.pass(after(5000 + REST_MS)));
    m.search(&text("pra"));
    assert!(m.pass(after(9000)).asks.is_empty(), "one is under way");
    let turn = m.hear(after(9001), &catch(ask, &["Praia"]));
    assert_eq!(m.found.len(), 0, "that was for other words");
    assert!(turn.asks.is_empty());
    assert_eq!(m.due(), Some(1_000_000 + 9001));
    number(&m.pass(after(9001)));
}

/// `time.find.late`
#[test]
fn what_was_found_for_other_words_is_not_taken_for_these() {
    let mut m = panel();
    let ask = look_for(&mut m, "pr", 0);
    m.hear(after(2000), &catch(ask, &["Prague", "Pretoria"]));
    assert_eq!(m.find.net, Net::Some);
    assert_eq!(m.find.brought, text("pr"));
    m.search(&text("pra"));
    assert_eq!(m.find.net, Net::Looking);
    assert_eq!(m.find.brought, text("pr"), "still those of before");
    let kept = id_of(&m, "Prague");
    let ask = number(&m.pass(after(9000)));
    m.hear(after(9100), &catch(ask, &["Praia", "Prague"]));
    let names: Vec<_> = m.found.iter().map(|it| string(&it.told.name)).collect();
    assert_eq!(names, ["Prague", "Praia"], "who was there stays first");
    assert_eq!(id_of(&m, "Prague"), kept);
    m.search(&text("p"));
    assert!(m.found.is_empty());
    let ask = look_for(&mut m, "xy", 20_000);
    m.hear(after(22_000), &catch(ask, &[]));
    assert_eq!(m.find.net, Net::None);
    let ask = look_for(&mut m, "xyz", 30_000);
    let catch = Catch::NoNetwork;
    m.hear(after(32_000), &News::Found { ask, catch });
    assert_eq!(m.bottom(1).say, Say::NoNetwork);
}

/// `time.find.looks`, `time.find.kept`
#[test]
fn a_found_place_is_saved_only_when_that_is_wanted_and_then_stays_chosen() {
    let mut m = panel();
    choose(&mut m, "Tokyo");
    let ask = look_for(&mut m, "pr", 0);
    m.hear(after(2000), &catch(ask, &["Prague"]));
    choose(&mut m, "Prague");
    assert!(m.pass(after(3000)).asks.is_empty());
    assert_eq!(m.why(Wish::Here), Some(Why::SaveFirst));
    let id = m.chosen.unwrap();
    let turn = m.wish(after(3000), Wish::Save);
    assert_eq!(turn.asks[0].want, Want::Save);
    assert_eq!(turn.asks[0].key, text("found Prague"));
    // The daemon gives it a name of its own.
    let mut cities = four();
    cities.push(Told {
        sky: Sky::Waiting,
        ..city("Prague", 60)
    });
    let turn = m.hear(after(3500), &told(cities, whereabouts("Oslo")));
    assert_eq!(turn.says, Some(Word::Saved(text("Prague"))));
    assert_eq!(m.chosen, Some(id));
    assert!(m.found.is_empty());
    m.search(&Vec::new());
    assert_eq!(chosen(&m), "Prague");
}

/// `time.find.kept`, with a daemon that gives a city the key of the place that was found.
#[test]
fn a_saved_place_stays_the_same_one_under_the_same_key() {
    let mut m = panel();
    let ask = look_for(&mut m, "pr", 0);
    m.hear(after(2000), &catch(ask, &["Prague"]));
    choose(&mut m, "Prague");
    let id = m.chosen;
    m.wish(after(3000), Wish::Save);
    let mut cities = four();
    cities.push(Told {
        key: text("found Prague"),
        ..city("Prague", 60)
    });
    let turn = m.hear(after(3500), &told(cities, whereabouts("Oslo")));
    assert_eq!(turn.says, Some(Word::Saved(text("Prague"))));
    assert_eq!(m.chosen, id);
    assert!(m.found.is_empty());
}

#[test]
fn a_cleared_search_leads_back_to_who_was_chosen_before() {
    let mut m = panel();
    choose(&mut m, "Tokyo");
    m.search(&text("ac"));
    choose(&mut m, "Accra");
    m.search(&Vec::new());
    assert_eq!(chosen(&m), "Tokyo");
}

// ---- What is asked ----

/// `time.ask.one`, `time.ask.truth`
#[test]
fn a_change_is_said_to_be_done_when_the_daemon_has_told_it() {
    let mut m = panel();
    choose(&mut m, "Tokyo");
    let id = m.chosen.unwrap();
    let ask = number(&m.wish(after(0), Wish::Here));
    assert_eq!(m.why(Wish::Automatic), Some(Why::Busy(Doing::Setting(id))));
    assert_eq!(m.bottom(4).colour, Colour::Busy);
    let turn = m.hear(after(100), &answer(ask, Reply::Done));
    assert_eq!(turn.says, None);
    let mut place = whereabouts("Tokyo");
    place.by_hand = true;
    let turn = m.hear(after(200), &told(four(), place));
    assert_eq!(turn.says, Some(Word::YouAreIn(text("Tokyo"), true)));
    assert_eq!(m.errand, None);
}

/// `time.ask.end`
#[test]
fn everything_comes_to_an_end() {
    let mut m = panel();
    choose(&mut m, "Accra");
    let id = m.chosen.unwrap();
    let doing = Doing::Removing(id);
    m.wish(after(0), Wish::Remove(id));
    let turn = m.pass(after(ANSWER_MS));
    assert_eq!(turn.says, Some(Word::NoAnswer(doing, text("Accra"))));
    let ask = number(&m.wish(after(40_000), Wish::Remove(id)));
    let turn = m.hear(after(40_100), &answer(ask, Reply::Refused));
    assert_eq!(turn.says, Some(Word::NotDone(doing, text("Accra"))));
    let ask = number(&m.wish(after(41_000), Wish::Look));
    m.hear(after(41_100), &answer(ask, Reply::Done));
    let turn = m.pass(after(41_100 + SHOW_MS));
    assert_eq!(turn.says, Some(Word::Still(text("Oslo"), false)));
    let ask = number(&m.wish(after(50_000), Wish::Read));
    let turn = m.hear(after(51_000), &answer(ask, Reply::Done));
    assert_eq!(turn.says, Some(Word::Read));
}

/// `time.ask.offered`, `time.keep.home`
#[test]
fn home_and_the_owners_place_stay() {
    let mut m = panel();
    let why = |m: &Model, name| m.why(Wish::Remove(id_of(m, name)));
    assert_eq!(why(&m, "Lima"), Some(Why::IsHome));
    assert_eq!(why(&m, "Oslo"), Some(Why::IsHere));
    assert_eq!(why(&m, "Accra"), None);
    let mut place = whereabouts("Oslo");
    place.doubt = Some(text("key Accra"));
    m.hear(at(START), &told(four(), place));
    assert_eq!(why(&m, "Accra"), Some(Why::PerhapsHere));
    let id = id_of(&m, "Lima");
    let turn = m.wish(at(START), Wish::Remove(id));
    assert!(turn.asks.is_empty());
    assert_eq!(turn.says, Some(Word::Why(Why::IsHome)));
}

#[test]
fn the_switch_keeps_the_place_or_finds_it() {
    let mut m = panel();
    let turn = m.wish(after(0), Wish::Automatic);
    assert_eq!(turn.asks[0].want, Want::Hold);
    let mut place = whereabouts("Oslo");
    place.by_hand = true;
    let turn = m.hear(after(100), &told(four(), place));
    assert_eq!(turn.says, Some(Word::Stays(text("Oslo"))));
    assert_eq!(m.why(Wish::Look), Some(Why::ByHand));
    let turn = m.wish(after(200), Wish::Automatic);
    assert_eq!(turn.asks[0].want, Want::Find);
    let turn = m.hear(after(300), &told(four(), whereabouts("Oslo")));
    assert_eq!(turn.says, Some(Word::YouAreIn(text("Oslo"), false)));
}

#[test]
fn a_daemon_that_goes_silent_ends_what_was_asked() {
    let mut m = panel();
    choose(&mut m, "Tokyo");
    m.wish(after(0), Wish::Here);
    let turn = m.hear(after(10), &News::Down);
    assert_eq!(turn.says, Some(Word::Gone));
    assert_eq!(m.errand, None);
    assert_eq!(m.why(Wish::Here), Some(Why::Down));
    assert_eq!(m.why(Wish::Read), None, "it can be asked again");
    let turn = m.hear(after(20), &told(four(), whereabouts("Oslo")));
    assert_eq!(turn.says, Some(Word::Back));
}

/// `time.clock.wake`, `time.ask.end`
#[test]
fn a_search_waits_for_a_daemon_that_is_gone() {
    let mut m = panel();
    m.search(&text("pra"));
    m.hear(after(100), &News::Down);
    assert!(m.pass(after(5000)).asks.is_empty());
    assert_eq!(m.due(), Some(1_000_000 + 60_000), "nothing but the minute");
    m.hear(after(9000), &told(four(), whereabouts("Oslo")));
    number(&m.pass(after(9000 + REST_MS)));
}

// ---- The weather ----

fn sky(now: Air, hours: &[Air]) -> Told {
    Told {
        sky: Sky::Read(forecast(START - 5, 0, now, hours)),
        ..city("Accra", 0)
    }
}

/// `time.sky.known`
#[test]
fn what_was_not_told_is_no_number() {
    let mut m = panel();
    let mut accra = city("Accra", 0);
    let nothing = Air {
        warm: None,
        feels: None,
        code: None,
        light: false,
        chance: None,
        falls: None,
        wind: None,
    };
    let Sky::Read(forecast) = &mut accra.sky else {
        panic!("a forecast");
    };
    forecast.now = None;
    for i in [0, 4, 5] {
        forecast.hours[i].air = nothing;
    }
    forecast.days.remove(2);
    let row = m.row(&time_weather_core::model::City {
        id: CityId(99),
        told: accra.clone(),
    });
    assert_eq!(row.air, None);
    let pieces = line(&accra, START);
    assert_eq!(pieces.len(), 2, "a line that ends where nothing is known");
    assert_eq!(pieces[0].last().unwrap().at, START - 20 + 4 * HOUR);
    assert_eq!(pieces[1][0].at, START - 20 + 6 * HOUR);
    let days = time_weather_core::sky::days(&accra, START);
    assert_eq!(days.len(), 7);
    assert_eq!(days[2].high, None);
    assert_eq!(
        outlook(&accra, START),
        Outlook::Partly { hours: 2, days: 1 }
    );
    let mut cities = four();
    cities[3] = accra;
    m.hear(at(START), &told(cities, whereabouts("Oslo")));
    choose(&mut m, "Accra");
    m.open_tab(Tab::Weather);
    m.move_key(MoveKey::Digit(1));
    m.move_key(MoveKey::Digit(3));
    let head = m.head(&m.this().unwrap().told);
    assert_eq!((head.warm, head.code), (None, None));
    assert!(matches!(m.bottom(4).say, Say::NothingKnown(_)));
}

/// `time.sky.old`
#[test]
fn an_old_reading_is_not_now() {
    let mut told_city = sky(air(300, 0), &[air(100, 3); 24]);
    let Sky::Read(forecast) = &mut told_city.sky else {
        panic!("a forecast");
    };
    let mut m = panel();
    forecast.read = START - 360;
    let city = time_weather_core::model::City {
        id: CityId(99),
        told: told_city.clone(),
    };
    assert_eq!(m.row(&city).air.unwrap().warm, Some(300));
    m.pass(at(START + 1));
    assert_eq!(m.row(&city).air.unwrap().warm, Some(100));
    assert_eq!(m.head(&told_city).read, Some(START - 360));
}

#[test]
fn facts_are_told_when_they_are_worth_it() {
    let mut m = panel();
    m.open_tab(Tab::Weather);
    let mild = sky(air(150, 2), &[air(150, 2); 24]);
    assert_eq!(m.head(&mild).facts, (None, None, None));
    let rough = Air {
        feels: Some(80),
        wind: Some(30),
        ..wet(63, 120)
    };
    let falls = Fact::Falls {
        snow: false,
        chance: Some(80),
        much: Some(120),
    };
    assert_eq!(
        m.head(&sky(rough, &[rough; 24])).facts,
        (
            Some(Fact::Feels(80)),
            Some(Fact::Wind(Some(30))),
            Some(falls)
        )
    );
    assert_eq!(
        [degrees(-5), degrees(-6), degrees(15), degrees(14)],
        [0, -1, 2, 1]
    );
}

/// `time.sky.says`
#[test]
fn the_sentence_tells_what_the_hours_mean() {
    let dry = air(150, 2);
    let says = |now: Air, hours: &[Air]| outlook(&sky(now, hours), START);
    let time = |hour: u32| When {
        day: None,
        time: Some(hour * 60),
    };
    let mut day = [dry; 24];
    // The first hour is the one that has begun; 23 whole ones and 40 minutes are left.
    assert_eq!(says(dry, &day), Outlook::DryFor(24));
    day[4] = wet(61, 40);
    let rain = Weather::Rain;
    assert_eq!(says(dry, &day), Outlook::From(rain, time(13)));
    day[6] = wet(65, 310);
    let most = Outlook::Most {
        snow: false,
        at: time(15),
        falls: 310,
    };
    assert_eq!(says(dry, &day), most);
    let mut day = [dry; 24];
    day[5].chance = Some(45);
    assert_eq!(says(dry, &day), Outlook::PerhapsFrom(time(14)));
    let drops = wet(51, 10);
    assert_eq!(says(drops, &[drops; 24]), Outlook::WetFor(24));
    assert_eq!(says(drops, &[dry; 24]), Outlook::DryFrom(time(10)));
    let mut day = [drops; 24];
    day[3..7].fill(dry);
    assert_eq!(says(drops, &day), Outlook::DryBetween(time(12), time(16)));
    day[5] = drops;
    assert_eq!(says(drops, &day), Outlook::OnAndOff(Falls::Drizzle));
    let snow = Air {
        falls: Some(20),
        ..wet(73, 0)
    };
    let day: [Air; 24] = std::array::from_fn(|i| if i % 2 == 0 { dry } else { snow });
    assert_eq!(says(drops, &day), Outlook::OnAndOff(Falls::Snow));
    assert_eq!(says(dry, &[]), Outlook::NoHours);
    assert_eq!(weather(None), Weather::Unknown);
}

#[test]
fn the_cities_stand_by_their_clocks() {
    let mut m = panel();
    let mut cities = four();
    cities.push(city("Berlin", 120));
    m.hear(at(START), &told(cities, whereabouts("Oslo")));
    choose(&mut m, "Berlin");
    let (lanes, lost) = m.lanes();
    assert!(lost.is_empty());
    let offsets: Vec<_> = lanes.iter().map(|lane| lane.offset).collect();
    assert_eq!(offsets, [-300, 0, 120, 540]);
    assert_eq!(
        lanes[2].cities,
        [id_of(&m, "Berlin"), id_of(&m, "Oslo")],
        "the chosen one speaks"
    );
    let berlin = &m.this().unwrap().told;
    assert_eq!(local(START, 120), m.local(berlin, START).unwrap());
}
