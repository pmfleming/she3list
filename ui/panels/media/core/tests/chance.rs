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
use media_core::aim::AimKey;
use media_core::model::{ANSWER_MS, Fate, Model, Moment, Next, READ_MS};
use media_core::news::Turn;
use media_core::seam::{Buttons, Can, Kind, News, PlayerId, Reply, Rules, Spot, Told, Want};
use media_core::show::{Mark, Stage, Why, Wish, Word};
use media_core::text::Text;
use proptest::prelude::*;

#[derive(Debug, Clone)]
enum Event {
    News(News),
    /// An answer to one of the last requests.
    Answer(u32, Reply),
    Wish(Wish),
    Choose(usize),
    Aim(AimKey),
    Hand(bool, bool, i32),
    DropAim,
    Search(bool),
    Open,
    Wait,
}

fn can() -> impl Strategy<Value = Can> {
    any::<[bool; 6]>().prop_map(|b| Can {
        play: b[0],
        pause: b[1],
        seek: b[2],
        next: b[3],
        previous: b[4],
        raise: b[5],
    })
}

fn kind() -> impl Strategy<Value = Kind> {
    prop_oneof![
        Just(Kind::Unknown),
        Just(Kind::Music),
        Just(Kind::Podcast),
        Just(Kind::Book),
        Just(Kind::Film),
    ]
}

fn buttons() -> impl Strategy<Value = Buttons> {
    prop_oneof![
        Just(Buttons::Automatic),
        Just(Buttons::Tracks),
        Just(Buttons::Seconds),
    ]
}

/// A place read up to a minute ago; `seen` is the age until [`dated`] puts it right.
fn spot() -> impl Strategy<Value = Option<Spot>> {
    proptest::option::weighted(
        0.8,
        (0..400_000u64, 0..60_000u64).prop_map(|(at, seen)| Spot { at, seen }),
    )
}

fn player() -> impl Strategy<Value = Told> {
    (
        (0..5u8, 0..3u8, kind(), any::<bool>()),
        proptest::option::weighted(0.8, prop_oneof![0..12_000u64, 0..400_000u64]),
        spot(),
        prop_oneof![Just(1000u32), 0..4000u32],
        prop_oneof![Just(ALL), can()],
        buttons(),
    )
        .prop_map(
            |((key, title, kind, plays), length, place, speed, can, buttons)| Told {
                key: text(&format!("p{key}")),
                kind,
                length,
                place,
                speed,
                can,
                buttons,
                ..told("", &format!("piece {title}"), plays, 0)
            },
        )
}

fn key() -> impl Strategy<Value = Option<Text>> {
    proptest::option::of((0..6u8).prop_map(|n| text(&format!("p{n}"))))
}

fn wish() -> impl Strategy<Value = Wish> {
    proptest::sample::select(wishes())
}

fn event() -> impl Strategy<Value = Event> {
    let reply = prop_oneof![
        3 => Just(Reply::Done),
        1 => Just(Reply::Refused),
        1 => Just(Reply::Unknown),
    ];
    let aim = prop_oneof![
        (-100..100i64).prop_map(AimKey::By),
        any::<bool>().prop_map(AimKey::Mark),
        Just(AimKey::Start),
        Just(AimKey::End),
        (0..10u32).prop_map(AimKey::Digit),
        Just(AimKey::Back),
    ];
    prop_oneof![
        5 => (proptest::collection::vec(player(), 0..6), key(), key())
            .prop_map(|(players, bar, kept)| Event::News(News::Told { players, bar, kept })),
        1 => (any::<bool>(), 0..100u32).prop_map(|(short_on_bar, short_s)| {
            Event::News(News::Rules(Rules { short_on_bar, short_s }))
        }),
        1 => (0..1440u32).prop_map(|m| Event::News(News::Silent(m))),
        1 => Just(Event::News(News::Down)),
        4 => (0..3u32, reply).prop_map(|(back, reply)| Event::Answer(back, reply)),
        8 => wish().prop_map(Event::Wish),
        2 => (0..6usize).prop_map(Event::Choose),
        3 => aim.prop_map(Event::Aim),
        1 => (any::<bool>(), any::<bool>(), -50..700i32)
            .prop_map(|(first, off, x)| Event::Hand(first, off, x)),
        1 => Just(Event::DropAim),
        1 => any::<bool>().prop_map(Event::Search),
        1 => Just(Event::Open),
        2 => Just(Event::Wait),
    ]
}

fn events() -> impl Strategy<Value = Vec<(u64, Event)>> {
    let wait = prop_oneof![5 => 0..900u64, 1 => 0..20_000u64];
    proptest::collection::vec((wait, event()), 1..60)
}

/// The ages of the places become moments.
fn dated(news: &News, now: u64) -> News {
    let mut news = news.clone();
    if let News::Told { players, .. } = &mut news {
        for p in players {
            if let Some(spot) = &mut p.place {
                spot.seen = now.saturating_sub(spot.seen);
            }
        }
    }
    news
}

fn run(m: &mut Model, moment: Moment, event: &Event) -> Turn {
    let nothing = || Turn {
        asks: Vec::new(),
        says: None,
    };
    match event {
        Event::News(news) => m.hear(moment, &dated(news, moment.now)),
        Event::Answer(back, reply) => {
            let ask = m.last_ask.wrapping_sub(*back);
            m.hear(moment, &News::Answer { ask, reply: *reply })
        }
        Event::Wish(wish) => m.wish(moment, *wish),
        Event::Open => m.open(moment),
        Event::Wait => m.pass(moment),
        Event::Choose(place) => {
            let turn = m.pass(moment);
            if let Some(id) = m.players.get(*place).map(|p| p.id) {
                m.choose(id);
            }
            turn
        }
        Event::Aim(key) => {
            m.aim_key(*key);
            nothing()
        }
        Event::Hand(first, off, x) => {
            m.aim_hand(*first, *off, *x, 16, 519);
            nothing()
        }
        Event::DropAim => {
            m.drop_aim();
            nothing()
        }
        Event::Search(on) => {
            m.search(*on);
            nothing()
        }
    }
}

/// What must be true at any moment.
fn is_consistent(m: &Model) -> Result<(), TestCaseError> {
    // media.list.once
    for (i, a) in m.players.iter().enumerate() {
        for b in &m.players[i + 1..] {
            prop_assert!(a.id != b.id, "two rows have one number");
            prop_assert!(a.key != b.key, "one player has two rows");
        }
    }
    // media.list.chosen
    let shown = m.players.iter().filter(|p| m.is_shown(p)).count();
    match m.here() {
        Some(p) => prop_assert!(m.is_shown(p), "the chosen one cannot be seen"),
        None => prop_assert!(shown == 0 && m.chosen.is_none(), "none is chosen"),
    }
    prop_assert_eq!(m.stage() == Stage::Players, shown > 0 && !m.is_down());
    // media.bar.one
    for id in [m.bar, m.kept].into_iter().flatten() {
        prop_assert!(m.player(id).is_some_and(|p| !p.closed));
    }
    for p in &m.players {
        // media.list.closed
        prop_assert!(!p.closed || m.is_chosen(p.id), "a closed one is left over");
        // media.place.end
        if let (Some(place), Some(length)) = (m.place(p), p.length) {
            prop_assert!(place <= length, "past the end");
        }
        prop_assert!(m.row(p).share.is_none_or(|s| s <= 1000));
        // media.jump.inside
        if let (Some(last), Mark::Aim(to) | Mark::Asked(to)) = (p.last_second(), m.line(p).mark) {
            prop_assert!(to <= last, "a jump past the end");
        }
        // Whoever surely plays is not remembered, closed or in doubt.
        if m.row(p).lit {
            prop_assert!(p.plays && !p.closed && !p.is_doubted() && !m.is_silent());
        }
    }
    // What is under way still has somebody it waits for, and an end.
    if let Some(errand) = &m.errand {
        prop_assert!(
            errand
                .parts
                .iter()
                .any(|p| matches!(p.fate, Fate::Open | Fate::Said))
        );
        prop_assert!(errand.until > m.moment.now);
        prop_assert!(errand.until <= m.moment.now + ANSWER_MS);
    }
    // media.ask.one: something waits only while something is under way.
    prop_assert!(m.next.is_none() || m.errand.is_some());
    if let Some(aim) = m.aim {
        let p = m.player(aim.player);
        prop_assert!(m.is_chosen(aim.player));
        prop_assert!(p.is_some_and(|p| p.piece == aim.piece && !p.closed && p.can.seek));
    }
    Ok(())
}

/// media.ask.can, media.jump.inside
fn is_allowed(m: &Model, turn: &Turn) -> Result<(), TestCaseError> {
    for ask in &turn.asks {
        let p = m.players.iter().find(|p| p.key == ask.key);
        let can = p.filter(|p| !p.closed).map(|p| p.can);
        let fine = match ask.want {
            Want::Follow | Want::Read | Want::Rules(_) => ask.key.is_empty(),
            Want::Audio => p.is_some(),
            Want::Keep | Want::Buttons(_) => can.is_some(),
            Want::Play => can.is_some_and(|c| c.play),
            Want::Pause => can.is_some_and(|c| c.pause),
            Want::Next => can.is_some_and(|c| c.next),
            Want::Previous => can.is_some_and(|c| c.previous),
            Want::Step(_) => can.is_some_and(|c| c.seek),
            Want::Raise => can.is_some_and(|c| c.raise),
            Want::Go { to, .. } => {
                let last = p.and_then(|p| p.last_second());
                can.is_some_and(|c| c.seek) && last.is_some_and(|last| to <= last * 1000)
            }
        };
        prop_assert!(fine, "{ask:?} of {p:?}");
    }
    Ok(())
}

/// The numbers of the rows, of those that are still there.
fn order(m: &Model, among: &[PlayerId]) -> Vec<PlayerId> {
    let ids = m.players.iter().map(|p| p.id);
    ids.filter(|id| among.contains(id)).collect()
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: ProptestConfig::default().cases.max(2000),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn any_events_leave_the_record_consistent(events in events()) {
        let mut m = Model::new(RULES, true);
        let mut now = 0;
        for (wait, event) in &events {
            now += wait;
            let moment = Moment { now, minute: 0 };
            let before = m.clone();
            let turn = run(&mut m, moment, event);
            is_consistent(&m)?;
            is_allowed(&m, &turn)?;
            // media.list.still
            let told = matches!(event, Event::News(News::Told { .. }));
            if told && !before.is_down() && before.stage() != Stage::New {
                let old: Vec<_> = before.players.iter().map(|p| p.id).collect();
                let left: Vec<_> = m.players.iter().map(|p| p.id).collect();
                prop_assert_eq!(order(&m, &old), order(&before, &left));
            }
            // media.place.still, media.place.forward: by time alone nothing moves
            // that does not play, and nothing goes back. A jump that ends is one.
            if let (Event::Wait, None) = (event, &before.errand) {
                for p in &m.players {
                    let Some(old) = before.player(p.id) else { continue };
                    let (then, now) = (before.place(old), m.place(p));
                    prop_assert!(now >= then);
                    if !before.surely_plays(old) {
                        prop_assert_eq!(now, then, "media.place.known");
                    }
                }
            }
            // media.jump.enter
            if matches!(event, Event::Aim(_) | Event::Hand(..) | Event::DropAim) {
                prop_assert!(turn.asks.is_empty());
            }
        }
        // media.end.sure
        let later = Moment { now: now + 3 * ANSWER_MS, minute: 0 };
        m.pass(Moment { now: now + ANSWER_MS, minute: 0 });
        m.pass(Moment { now: now + 2 * ANSWER_MS, minute: 0 });
        m.pass(Moment { now: now + READ_MS, minute: 0 });
        m.pass(later);
        prop_assert!(m.errand.is_none() && m.next.is_none() && m.reading.is_none());
    }

    #[test]
    fn what_is_offered_does_something_and_nothing_else_does(events in events(), wish in wish()) {
        let mut m = Model::new(RULES, true);
        let mut now = 0;
        for (wait, event) in &events {
            now += wait;
            run(&mut m, Moment { now, minute: 0 }, event);
        }
        let moment = m.moment;
        let before = m.clone();
        let why = m.why(wish);
        let turn = m.wish(moment, wish);
        match why {
            Some(why) => {
                prop_assert_eq!(turn.says, Some(Word::Why(why)));
                prop_assert!(turn.asks.is_empty());
                prop_assert_eq!(m, before);
            }
            None => {
                let done = !turn.asks.is_empty() || turn.says.is_some() || m != before;
                // To choose what is chosen already is no news, nor is it to move the
                // mark further where the piece ends.
                let same = before.aim.is_some()
                    || matches!(wish, Wish::Buttons(_) | Wish::PauseAll | Wish::PlayOrPause);
                prop_assert!(done || same, "{:?} does nothing", wish);
            }
        }
    }

    // media.stop.only, media.stop.next
    #[test]
    fn stopping_only_ever_pauses(events in events()) {
        let mut m = Model::new(RULES, true);
        let mut now = 0;
        for (wait, event) in &events {
            now += wait;
            run(&mut m, Moment { now, minute: 0 }, event);
        }
        let moment = m.moment;
        let list = m.stoppable();
        let busy = m.errand.is_some();
        prop_assert!(!matches!(m.why(Wish::PauseAll), Some(Why::Busy(_))));
        let turn = m.wish(moment, Wish::PauseAll);
        prop_assert!(turn.asks.iter().all(|a| a.want == Want::Pause));
        if m.is_down() || list.is_empty() {
            prop_assert!(turn.asks.is_empty());
        } else if busy {
            let waits = matches!(&m.next, Some(Next::Pause(all)) if list.iter().all(|id| all.contains(id)));
            prop_assert!(waits);
        } else {
            prop_assert_eq!(turn.asks.len(), list.len());
        }
    }

    // media.place.wake
    #[test]
    fn it_wakes_when_the_shown_second_changes(
        at in 0..400_000u64,
        seen in 0..100_000u64,
        speed in 0..4000u32,
        length in proptest::option::of(1..400_000u64),
        later in 0..100_000u64,
    ) {
        use media_core::time::{next_second, place_at, seconds};
        let spot = Spot { at: at.min(length.unwrap_or(u64::MAX)), seen };
        let now = seen + later;
        let shown = |now| {
            let place = place_at(spot, speed, true, length, now);
            (seconds(place), Some(place) == length)
        };
        match next_second(spot, speed, length, now) {
            Some(next) => {
                prop_assert!(next > now);
                prop_assert!(shown(next) != shown(now));
                prop_assert_eq!(shown(next - 1), shown(now));
            }
            None => prop_assert_eq!(shown(now), shown(now + 10_000_000)),
        }
    }

    #[test]
    fn typed_digits_never_leave_the_piece(digits in proptest::collection::vec(0..10u32, 0..12), length in 0..400_000u64) {
        use media_core::time::Typed;
        let mut typed = Typed::nothing();
        for digit in digits {
            typed = typed.and(digit, length);
            prop_assert!(typed.seconds() <= length || typed.count == 1);
            prop_assert!(typed.count <= 6);
        }
    }
}
