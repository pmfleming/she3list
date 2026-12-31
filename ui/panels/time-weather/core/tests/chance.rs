//! The promises marked P in `../../SPECS.md`, section 4, on random events: messages of
//! a daemon that says anything at all, keys at any moment, and any time between them.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod common;

use common::*;
use proptest::prelude::*;
use time_weather_core::date::{DAY, HOUR, Minute, date, time_of};
use time_weather_core::find::{GAP_MS, Net};
use time_weather_core::model::{ANSWER_MS, Doing, Model, READ_MS, SHOW_MS, Tab};
use time_weather_core::news::Turn;
use time_weather_core::seam::*;
use time_weather_core::shift::{Hit, MoveKey, REACH, Shift};
use time_weather_core::show::{Wish, Word};
use time_weather_core::sky::{self, OLD, Outlook, When, is_wet, line, outlook, when};

const NAMES: [&str; 6] = ["Oslo", "Lima", "Accra", "Tokyo", "Cairo", "Quito"];

#[derive(Debug, Clone)]
enum Event {
    News(News),
    /// An answer to one of the last requests.
    Answer(u32, Reply),
    Found(u32, Catch),
    Wish(u8),
    Choose(usize),
    Key(MoveKey),
    Take,
    Keep,
    GiveBack,
    Grab,
    Roll(i64),
    Drag(Option<(bool, i64)>),
    LetGo(Option<(bool, i64)>),
    Point(Option<(bool, i64)>),
    Tab(bool),
    Search(String),
    Open,
    Wait,
    /// The clock on the wall is set by so many minutes.
    Set(i64),
}

fn some<T: std::fmt::Debug + Clone + 'static>(
    value: impl Strategy<Value = T> + 'static,
) -> BoxedStrategy<Option<T>> {
    proptest::option::weighted(0.85, value).boxed()
}

fn some_air() -> impl Strategy<Value = Air> {
    let codes = [0u32, 1, 2, 3, 45, 51, 53, 61, 63, 65, 71, 73, 80, 85, 95];
    (
        some(-300..450i32),
        some(-300..450i32),
        some(proptest::sample::select(codes.to_vec())),
        any::<bool>(),
        some(0..101u32),
        some(prop_oneof![3 => Just(0u32), 1 => 1..900u32]),
        some(0..120u32),
    )
        .prop_map(|(warm, feels, code, light, chance, falls, wind)| Air {
            warm,
            feels,
            code,
            light,
            chance,
            falls,
            wind,
        })
}

/// Most of the time everything is known.
fn whole_air() -> impl Strategy<Value = Air> {
    (some_air(), any::<bool>()).prop_map(|(air, dry)| Air {
        warm: air.warm.or(Some(100)),
        code: air
            .code
            .or(Some(3))
            .filter(|code| !dry || *code < 50)
            .or(Some(1)),
        falls: air.falls.filter(|_| !dry).or(Some(0)),
        chance: air.chance.filter(|_| !dry).or(Some(10)),
        ..air
    })
}

fn weather() -> impl Strategy<Value = Sky> {
    let hours = prop_oneof![
        3 => proptest::collection::vec(whole_air(), 0..26).boxed(),
        1 => proptest::collection::vec(some_air(), 0..26).boxed(),
    ];
    let read = (0..700i64, some(whole_air()), hours, 0..8usize);
    prop_oneof![
        8 => read.prop_map(|(age, now, hours, days)| {
            let mut all = forecast(START - age, 0, air(0, 0), &hours);
            all.now = now;
            all.days.truncate(days);
            Sky::Read(all)
        }),
        1 => Just(Sky::None),
        1 => Just(Sky::Waiting),
        1 => Just(Sky::Failed),
    ]
}

fn told_city() -> impl Strategy<Value = Told> {
    let offsets = [-600, -300, 0, 60, 60, 120, 345, 540, 780];
    (
        0..NAMES.len(),
        proptest::sample::select(offsets.to_vec()),
        proptest::option::weighted(0.2, 1..3000i64),
        weather(),
        (any::<bool>(), any::<bool>()),
    )
        .prop_map(|(name, offset, until, sky, (saved, lit))| {
            let mut told = city(NAMES[name], offset);
            told.clock = Some(Clock {
                offset,
                until: until.map(|m| START + m),
            });
            told.saved = saved || name < 4;
            told.home = name == 1;
            told.sky = sky;
            if !lit {
                for sun in &mut told.sun {
                    sun.light = Light::Never;
                }
            }
            told
        })
}

fn some_key() -> impl Strategy<Value = Option<Text8>> {
    proptest::option::of(0..NAMES.len()).prop_map(|n| n.map(|n| format!("key {}", NAMES[n])))
}
type Text8 = String;

fn news() -> impl Strategy<Value = News> {
    (
        proptest::collection::vec(told_city(), 0..7),
        some_key(),
        proptest::option::weighted(0.15, some_key()),
        any::<[bool; 2]>(),
        proptest::bool::weighted(0.15),
    )
        .prop_map(
            |(cities, here, doubt, [by_hand, disagree], paused)| News::Told {
                cities,
                place: Whereabouts {
                    here: here.map(|key| text(&key)),
                    doubt: doubt.flatten().map(|key| text(&key)),
                    by_hand,
                    paused,
                    disagree,
                },
            },
        )
}

fn key() -> impl Strategy<Value = MoveKey> {
    prop_oneof![
        4 => any::<[bool; 2]>().prop_map(|[on, far]| MoveKey::Along { on, far }),
        1 => Just(MoveKey::Up),
        1 => Just(MoveKey::Down),
        1 => Just(MoveKey::First),
        1 => Just(MoveKey::Last),
        4 => (0..10u32).prop_map(MoveKey::Digit),
        1 => Just(MoveKey::Colon),
        1 => Just(MoveKey::Back),
    ]
}

fn event() -> impl Strategy<Value = Event> {
    let reply = prop_oneof![
        3 => Just(Reply::Done),
        1 => Just(Reply::Refused),
        1 => Just(Reply::Unknown),
    ];
    let hit = || proptest::option::of((any::<bool>(), -100..1600i64));
    let places = proptest::collection::vec((0..NAMES.len(), 0..3i32), 0..5);
    let places = places.prop_map(|all| {
        let all = all.into_iter().map(|(n, h)| found(NAMES[n], h * 60));
        Catch::Places(all.collect())
    });
    let catch = prop_oneof![4 => places, 1 => Just(Catch::NoNetwork), 1 => Just(Catch::Failed)];
    prop_oneof![
        6 => news().prop_map(Event::News),
        1 => Just(Event::News(News::Down)),
        4 => (0..3u32, reply).prop_map(|(back, reply)| Event::Answer(back, reply)),
        4 => (0..3u32, catch).prop_map(|(back, catch)| Event::Found(back, catch)),
        8 => (0..7u8).prop_map(Event::Wish),
        3 => (0..8usize).prop_map(Event::Choose),
        10 => key().prop_map(Event::Key),
        1 => Just(Event::Take),
        1 => Just(Event::Keep),
        1 => Just(Event::GiveBack),
        1 => Just(Event::Grab),
        2 => (-3000..3000i64).prop_map(Event::Roll),
        1 => hit().prop_map(Event::Drag),
        1 => hit().prop_map(Event::LetGo),
        1 => hit().prop_map(Event::Point),
        2 => any::<bool>().prop_map(Event::Tab),
        5 => "[a-c]{0,3}".prop_map(Event::Search),
        1 => Just(Event::Open),
        2 => Just(Event::Wait),
        1 => (-30..30i64).prop_map(Event::Set),
    ]
}

fn events() -> impl Strategy<Value = Vec<(u64, Event)>> {
    let wait = prop_oneof![5 => 0..900u64, 1 => 0..200_000u64];
    proptest::collection::vec((wait, event()), 1..70)
}

fn hit(m: &Model, hit: Option<(bool, i64)>) -> Option<Hit> {
    hit.map(|(day, n)| {
        if day {
            let today = m.this().and_then(|it| m.today(&it.told)).unwrap_or(0);
            Hit::Day(today + n.rem_euclid(7))
        } else {
            Hit::Moment(m.minute() + n)
        }
    })
}

fn wish(m: &Model, n: u8) -> Wish {
    match n {
        0 => Wish::Now,
        1 => Wish::Here,
        2 => Wish::Look,
        3 => Wish::Automatic,
        4 => Wish::Save,
        5 => m.chosen.map_or(Wish::Read, Wish::Remove),
        _ => Wish::Read,
    }
}

fn run(m: &mut Model, now: Now, event: &Event) -> Turn {
    let back = |m: &Model, back: u32| m.last_ask.wrapping_sub(back);
    match event {
        Event::News(news) => return m.hear(now, news),
        Event::Answer(n, reply) => {
            let ask = back(m, *n);
            return m.hear(now, &News::Answer { ask, reply: *reply });
        }
        Event::Found(n, catch) => {
            let (ask, catch) = (back(m, *n), catch.clone());
            return m.hear(now, &News::Found { ask, catch });
        }
        Event::Wish(n) => {
            let wish = wish(m, *n);
            return m.wish(now, wish);
        }
        Event::Open => return m.open(now),
        _ => {}
    }
    let turn = m.pass(now);
    match event {
        Event::Choose(n) => {
            let all: Vec<_> = m.cities.iter().chain(&m.found).map(|it| it.id).collect();
            if let Some(id) = all.get(*n) {
                m.choose(*id);
            }
        }
        Event::Key(key) => {
            m.move_key(*key);
        }
        Event::Take => m.take(),
        Event::Keep => m.keep(),
        Event::GiveBack => m.give_back(),
        Event::Grab => m.grab(),
        Event::Roll(by) => m.roll(*by),
        Event::Drag(to) => m.drag_to(hit(m, *to)),
        Event::LetGo(to) => {
            m.let_go(hit(m, *to));
        }
        Event::Point(to) => m.point(hit(m, *to)),
        Event::Tab(weather) => m.open_tab(if *weather { Tab::Weather } else { Tab::Time }),
        Event::Search(words) => m.search(&text(words)),
        _ => {}
    }
    turn
}

/// What must be true at any moment.
fn is_consistent(m: &Model) -> Result<(), TestCaseError> {
    let all: Vec<_> = m.cities.iter().chain(&m.found).collect();
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            // time.list.once
            prop_assert!(a.id != b.id, "two rows have one number");
            prop_assert!(a.told.place != b.told.place, "one place has two rows");
        }
        // time.clock.minute, time.clock.sure
        let at = m.moment();
        let clock = a.told.clock.unwrap();
        let sure = clock.until.is_none_or(|until| at < until);
        let shown = at + i64::from(clock.offset);
        prop_assert_eq!(m.local(&a.told, at), sure.then_some(shown));
    }
    // time.list.order
    let rank = |id| {
        let city = m.city(id).unwrap();
        (!m.is_here(id), !city.told.home, city.told.sorted.clone())
    };
    let order: Vec<_> = m.cities.iter().map(|it| rank(it.id)).collect();
    prop_assert!(order.is_sorted(), "the rows are out of order");
    // time.list.chosen
    prop_assert_eq!(m.this().is_some(), !all.is_empty());
    prop_assert_eq!(m.this().is_some(), m.chosen.is_some());
    // time.move.range
    for shift in [
        Some(m.shift),
        m.before,
        m.look,
        m.hand.map(|hand| hand.from),
    ] {
        let Some(at) = shift.and_then(|shift| shift.at) else {
            continue;
        };
        prop_assert!(at > m.minute() && at <= m.minute() + REACH);
        let clock = m.this().unwrap().told.clock.unwrap();
        prop_assert!(clock.until.is_none_or(|until| at < until));
    }
    // time.day.still
    prop_assert!(m.tab == Tab::Weather || m.shift.day.is_none());
    // time.ask.end
    if let Some(errand) = &m.errand {
        prop_assert!(errand.until <= m.now.ms + ANSWER_MS.max(SHOW_MS));
        prop_assert!(errand.until > m.now.ms && m.due().unwrap() <= errand.until);
    }
    if let Some(reading) = m.reading {
        prop_assert!(reading.until > m.now.ms && reading.until <= m.now.ms + READ_MS);
    }
    // time.find.late
    if m.find.net == Net::Some {
        prop_assert_eq!(&m.find.brought, &m.find.words);
    }
    prop_assert!(m.found.iter().all(|it| !it.told.saved));
    // time.clock.wake
    let due = m.due().unwrap();
    let next = (m.minute() + 1) * 60_000;
    prop_assert!(due <= m.now.ms + (next - m.now.utc) as u64);
    // After a call nothing is due any more: it would be called again and again.
    let mut later = m.clone();
    later.pass(m.now);
    prop_assert!(later.due().unwrap() > m.now.ms);
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1500))]

    #[test]
    fn whatever_happens_the_record_makes_sense(events in events()) {
        let mut m = Model::new(at(START));
        let (mut ms, mut set) = (0, 0);
        let mut searches: Vec<u64> = Vec::new();
        for (wait, event) in &events {
            ms += wait;
            if let Event::Set(by) = event {
                set += by * 60_000;
            }
            let now = after(ms);
            let now = Now { utc: now.utc + set, ..now };
            let before = m.clone();
            let turn = run(&mut m, now, event);
            is_consistent(&m).map_err(|e| {
                TestCaseError::fail(format!("after {event:?}: {e}"))
            })?;
            for ask in &turn.asks {
                match &ask.want {
                    // time.find.gap
                    Want::Search(words) => {
                        prop_assert!(words.len() >= 2);
                        if let Some(last) = searches.last() {
                            prop_assert!(ms >= last + GAP_MS);
                        }
                        prop_assert!(before.find.ask.is_none()
                            || before.find.at <= now.ms || before.find.ask != m.find.ask);
                        searches.push(ms);
                    }
                    // time.keep.home, by the record at that moment
                    Want::Remove => {
                        let city = m.city(m.chosen.unwrap()).unwrap();
                        prop_assert!(city.told.saved && !city.told.home);
                        prop_assert!(!m.is_here(city.id) && !m.is_doubted(city.id));
                    }
                    // time.find.looks
                    Want::Save => prop_assert!(matches!(event, Event::Wish(4))),
                    _ => {}
                }
            }
            // time.ask.one, time.ask.offered
            if let Event::Wish(n) = event {
                let mut then = before.clone();
                then.pass(now);
                let wish = wish(&before, *n);
                match then.why(wish) {
                    Some(why) => {
                        prop_assert_eq!(turn.says, Some(Word::Why(why)));
                        prop_assert!(turn.asks.iter().all(|ask| matches!(ask.want, Want::Search(_))));
                    }
                    None if wish == Wish::Now => prop_assert!(m.shift.is_now()),
                    None => prop_assert!(!turn.asks.is_empty()),
                }
            }
            // time.move.enter
            if matches!(event, Event::GiveBack) && let Some(kept) = before.before {
                prop_assert!(m.shift == kept || kept.at.is_some_and(|at| at <= m.minute())
                    || kept.day.is_some());
            }
            // time.move.passes. A search that ends can take the chosen place with it.
            if let (Some(at), Event::Wait) = (before.shift.at, event)
                && m.chosen == before.chosen
            {
                prop_assert_eq!(m.shift.at, (at > m.minute()).then_some(at));
            }
        }
    }

    /// `time.move.typed`
    #[test]
    fn four_digits_lead_there_or_say_why(time in 0..1440u32, offset in -700..800i32, now in 0..1440i64) {
        let mut m = Model::new(at(START + now));
        let cities = vec![city("Oslo", offset)];
        m.hear(at(START + now), &told(cities, whereabouts("Oslo")));
        for digit in format!("{:02}{:02}", time / 60, time % 60).bytes() {
            m.move_key(MoveKey::Digit(u32::from(digit - b'0')));
        }
        let told = &m.this().unwrap().told;
        let local = m.local(told, m.minute()).unwrap();
        if m.typed.bad.is_some() {
            prop_assert_eq!(time_of(local), time);
        } else {
            let at = m.shift.at.unwrap();
            prop_assert_eq!(time_of(m.local(told, at).unwrap()), time);
        }
    }

    /// `time.date.right`: against counting day by day.
    #[test]
    fn dates_go_on_day_by_day(day in -200_000..200_000i64) {
        let (a, b) = (date(day), date(day + 1));
        prop_assert_eq!((a.weekday + 1) % 7, b.weekday);
        let leap = a.year % 4 == 0 && (a.year % 100 != 0 || a.year % 400 == 0);
        let long = match a.month {
            2 => 28 + u32::from(leap),
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        let next = if a.day < long {
            (a.year, a.month, a.day + 1)
        } else if a.month < 12 {
            (a.year, a.month + 1, 1)
        } else {
            (a.year + 1, 1, 1)
        };
        prop_assert_eq!((b.year, b.month, b.day), next);
    }

    /// `time.sky.known`, `time.sky.old`
    #[test]
    fn no_number_is_made_up(sky in weather(), wait in 0..900i64) {
        let told = Told { sky, ..city("Accra", 0) };
        let now = START + wait;
        let mut temperatures: Vec<i32> = Vec::new();
        if let Sky::Read(forecast) = &told.sky {
            let fresh = now - forecast.read <= OLD;
            if fresh {
                temperatures.extend(forecast.now.and_then(|air| air.warm));
            }
            temperatures.extend(forecast.hours.iter().filter_map(|hour| hour.air.warm));
        }
        for piece in line(&told, now) {
            prop_assert!(piece.len() >= 2);
            prop_assert!(piece.is_sorted_by(|a, b| a.at < b.at));
            for mark in piece {
                prop_assert!(temperatures.contains(&mark.warm));
                prop_assert!(mark.at >= now && mark.at <= now + DAY + HOUR);
            }
        }
        if let Some(air) = sky::air_now(&told, now) {
            prop_assert!(air.warm.is_none_or(|warm| temperatures.contains(&warm)));
        }
    }

    /// `time.sky.says`
    #[test]
    fn the_sentence_is_true(sky in weather()) {
        let told = Told { sky, ..city("Accra", 0) };
        let clock = told.clock.unwrap();
        let Sky::Read(forecast) = &told.sky else {
            return Ok(());
        };
        let end = sky::end(&told).unwrap_or(START).min(START + DAY);
        let ahead = |hour: &&Hour| hour.at > START && hour.at < end;
        let ahead: Vec<_> = forecast.hours.iter().filter(ahead).collect();
        let likely = |air: &Air| air.chance.is_some_and(|chance| chance >= 40);
        let at = |words: When| -> Minute {
            let found = ahead.iter().find(|hour| when(clock, START, hour.at) == words);
            found.expect("a known hour").at
        };
        let dry = |from: Minute, to: Minute| {
            let mut between = ahead.iter().filter(|hour| hour.at >= from && hour.at < to);
            between.all(|hour| !is_wet(&hour.air) && !likely(&hour.air))
        };
        match outlook(&told, START) {
            Outlook::DryFor(_) => prop_assert!(dry(START, end)),
            Outlook::DryFrom(from) => prop_assert!(dry(at(from), end)),
            Outlook::DryBetween(from, to) => prop_assert!(dry(at(from), at(to))),
            Outlook::WetFor(_) => prop_assert!(ahead.iter().all(|hour| is_wet(&hour.air))),
            Outlook::From(_, from) => {
                let before = ahead.iter().filter(|hour| hour.at < at(from));
                prop_assert!(before.into_iter().all(|hour| !is_wet(&hour.air)));
            }
            Outlook::Most { falls, at: then, .. } => {
                prop_assert!(ahead.iter().all(|hour| hour.air.falls.unwrap() <= falls));
                let hour = ahead.iter().find(|hour| hour.at == at(then)).unwrap();
                prop_assert_eq!(hour.air.falls, Some(falls));
            }
            Outlook::Partly { hours, .. } => prop_assert!(hours <= 24),
            _ => {}
        }
    }

    /// `time.move.same`
    #[test]
    fn another_city_shows_the_same_moment(by in 1..1400i64) {
        let mut m = panel();
        m.grab();
        m.roll(by);
        let shift = m.shift;
        for name in ["Tokyo", "Lima", "Accra"] {
            choose(&mut m, name);
            prop_assert_eq!(m.shift, shift);
        }
        prop_assert_eq!(m.shift.day, None);
        prop_assert!(shift == Shift::none() || m.moment() > m.minute());
    }
}

/// Every day under way ends: nothing is left once nobody answers.
#[test]
fn nothing_is_under_way_for_ever() {
    for n in 1..7 {
        let mut m = panel();
        choose(&mut m, "Accra");
        let wish = wish(&m, n);
        m.wish(after(0), wish);
        m.pass(after(ANSWER_MS + READ_MS));
        assert_eq!((m.errand.clone(), m.reading), (None, None), "{wish:?}");
        assert!(!matches!(m.errand, Some(ref e) if e.doing == Doing::Looking));
    }
}
