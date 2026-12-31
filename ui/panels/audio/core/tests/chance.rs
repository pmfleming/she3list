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

use audio_core::gate::Gate;
use audio_core::hand::{LevelKey, Touch};
use audio_core::level;
use audio_core::model::{ANSWER_MS, Goes, HEARD_MS, LOST_MS, Model, READ_MS, SHOW_MS, Service};
use audio_core::news::Turn;
use audio_core::seam::*;
use audio_core::seats::{SEATS, window};
use audio_core::show::{End, Stage, Why, Word};
use audio_core::wish::{Walk, Wish};
use common::*;
use proptest::prelude::*;

const WISHES: [Wish; 14] = [
    Wish::Use,
    Wish::Level,
    Wish::Send,
    Wish::Quieter,
    Wish::Louder,
    Wish::Mute,
    Wish::Bluetooth,
    Wish::Mixer,
    Wish::Music,
    Wish::Check,
    Wish::Gate,
    Wish::Read,
    Wish::Set(Setting::Calls, false),
    Wish::Set(Setting::Pause, true),
];

#[derive(Debug, Clone)]
enum Event {
    News(News),
    /// The daemon shows what was asked last as done.
    Obey,
    /// An answer to one of the last requests.
    Answer(u32, Reply),
    Wish(usize),
    Choose(usize),
    Take,
    Key(LevelKey),
    Grab(Option<Touch>),
    Drag(Option<Touch>),
    Keep,
    GiveBack,
    Aim(Walk),
    SendAim,
    Pull(usize, usize),
    Look(Walk),
    Open,
    Wait,
}

fn a_level() -> impl Strategy<Value = Option<i64>> {
    prop_oneof![
        8 => (0..=100i64).prop_map(Some),
        1 => (101..=400i64).prop_map(Some),
        1 => prop_oneof![Just(-1i64), Just(9000), Just(i64::MIN), Just(i64::MAX)].prop_map(Some),
        1 => Just(None),
    ]
}

fn a_mute() -> impl Strategy<Value = Option<bool>> {
    prop_oneof![5 => any::<bool>().prop_map(Some), 1 => Just(None)]
}

/// Any of the things there can be, each as it may be.
fn a_state() -> impl Strategy<Value = State> {
    let one = || (any::<[bool; 6]>(), a_level(), a_mute(), 0..5usize);
    let things = proptest::collection::vec(one(), 9);
    let used = (0..5usize, 0..4usize);
    (things, used, any::<[bool; 2]>(), 0..10u8).prop_map(|(facts, (out, mic), calls, whole)| {
        let [buds, ear] = headset("Buds");
        let [pods, pod] = headset("Pods");
        let all = [
            output("Box"),
            buds,
            pods,
            microphone("Desk"),
            ear,
            pod,
            player("Radio", "Box"),
            player("Web", "Buds"),
            listener("Talk", "Desk"),
        ];
        let outputs = ["Box", "Buds", "Pods", "Hall", ""];
        let mut things = Vec::new();
        for (mut told, (is, level, muted, at)) in all.into_iter().zip(facts) {
            let [here, _, plays, paused, call, kept] = is;
            if !here {
                continue;
            }
            told.level = level;
            told.muted = muted;
            let key = |name: &str| (!name.is_empty()).then(|| text(&format!("key {name}")));
            if told.kind == Kind::Program {
                told.plays = told.plays || plays;
                told.paused = paused;
                told.at = key(outputs[at]);
                told.goal = kept.then(|| Goal {
                    key: text(&format!("key {}", outputs[3 - at.min(3)])),
                    name: text(outputs[3 - at.min(3)]),
                });
            } else {
                told.call = call && told.pair.is_some();
            }
            things.push(told);
        }
        let mut state = state(
            things,
            outputs[out],
            ["Desk", "Buds ear", "Pods ear", ""][mic],
        );
        state.settings.calls = calls[0].then_some(calls[1]);
        state.whole = whole != 0;
        state
    })
}

fn a_touch() -> impl Strategy<Value = Option<Touch>> {
    let touch = (0..=100u32, prop_oneof![3 => 0..8u32, 1 => 0..60u32]);
    proptest::option::weighted(0.9, touch.prop_map(|(level, off)| Touch { level, off }))
}

fn a_key() -> impl Strategy<Value = LevelKey> {
    prop_oneof![
        5 => any::<[bool; 2]>().prop_map(|[up, far]| LevelKey::Step { up, far }),
        1 => Just(LevelKey::Least),
        1 => Just(LevelKey::Most),
        4 => (0..10u32).prop_map(LevelKey::Digit),
        1 => Just(LevelKey::Back),
    ]
}

fn a_walk() -> impl Strategy<Value = Walk> {
    prop_oneof![
        Just(Walk::Up),
        Just(Walk::Down),
        Just(Walk::First),
        Just(Walk::Last)
    ]
}

fn an_event() -> impl Strategy<Value = Event> {
    let reply = prop_oneof![
        4 => Just(Reply::Done),
        1 => Just(Reply::Refused),
        1 => Just(Reply::Unknown),
    ];
    prop_oneof![
        3 => a_state().prop_map(|state| Event::News(News::Told(state))),
        1 => Just(Event::News(News::Down)),
        1 => (0..200u32).prop_map(|share| Event::News(News::Heard(share))),
        8 => Just(Event::Obey),
        6 => (0..3u32, reply).prop_map(|(back, reply)| Event::Answer(back, reply)),
        12 => (0..WISHES.len()).prop_map(Event::Wish),
        5 => (0..9usize).prop_map(Event::Choose),
        4 => Just(Event::Take),
        8 => a_key().prop_map(Event::Key),
        2 => a_touch().prop_map(Event::Grab),
        3 => a_touch().prop_map(Event::Drag),
        2 => Just(Event::Keep),
        2 => Just(Event::GiveBack),
        3 => a_walk().prop_map(Event::Aim),
        2 => Just(Event::SendAim),
        1 => (0..9usize, 0..9usize).prop_map(|(a, b)| Event::Pull(a, b)),
        2 => a_walk().prop_map(Event::Look),
        1 => Just(Event::Open),
        2 => Just(Event::Wait),
    ]
}

fn events() -> impl Strategy<Value = Vec<(u64, Event)>> {
    let wait = prop_oneof![8 => 0..300u64, 1 => 0..12_000u64];
    proptest::collection::vec((wait, an_event()), 1..60)
}

/// What a daemon would tell after it has done what was asked.
fn obey(told: &mut State, ask: &Ask) {
    let all = &mut told.things;
    let one = |all: &mut Vec<Told>, key: &audio_core::text::Text| {
        all.iter().position(|it| it.key == *key)
    };
    let at = one(all, &ask.key);
    match (&ask.want, at) {
        (Want::Level { to, muted }, Some(at)) => {
            all[at].level = Some(i64::from(*to));
            all[at].muted = muted.or(all[at].muted);
        }
        (Want::Step(by), Some(at)) => {
            let level = all[at].level.unwrap_or(0).clamp(0, 100);
            all[at].level = Some((level + by).clamp(0, 100));
            all[at].muted = Some(false);
        }
        (Want::Mute(muted), Some(at)) => all[at].muted = Some(*muted),
        (Want::Open, Some(at)) => all[at].muted = Some(false),
        (Want::Shut, _) => {
            let microphones = all.iter_mut().filter(|it| it.kind == Kind::Microphone);
            microphones.for_each(|it| it.muted = Some(true));
        }
        (Want::Use, Some(at)) if all[at].kind == Kind::Output => {
            told.output = Some(ask.key.clone());
        }
        (Want::Use, Some(at)) => {
            all[at].muted = Some(true);
            told.microphone = Some(ask.key.clone());
        }
        (Want::Send(to), Some(at)) => {
            all[at].goal = to.clone().map(|key| Goal {
                name: key.clone(),
                key,
            });
        }
        (Want::Set(Setting::Calls, on), _) => told.settings.calls = Some(*on),
        (Want::Set(Setting::Pause, on), _) => told.settings.pause = Some(*on),
        _ => {}
    }
}

fn run(m: &mut Model, now: Now, event: &Event, told: &mut State, last: &Option<Ask>) -> Turn {
    let some = |m: &Model, n: usize| m.things.get(n).map(|it| it.id);
    match event {
        Event::News(news) => {
            if let News::Told(state) = news {
                *told = state.clone();
            }
            return m.hear(now, news);
        }
        Event::Obey => {
            if let Some(ask) = last {
                obey(told, ask);
                let mut turn = m.hear(now, &answer(ask.number, Reply::Done));
                let more = m.hear(now, &News::Told(told.clone()));
                turn.asks.extend(more.asks);
                turn.says.extend(more.says);
                return turn;
            }
        }
        Event::Answer(back, reply) => {
            let ask = m.last_ask.wrapping_sub(*back);
            return m.hear(now, &answer(ask, *reply));
        }
        Event::Wish(n) => return m.wish(now, WISHES[*n]),
        Event::SendAim => return m.send_aim(now),
        Event::Open => return m.open(now),
        Event::Pull(a, b) => {
            if let (Some(a), Some(b)) = (some(m, *a), some(m, *b)) {
                return m.pull(now, a, b);
            }
        }
        _ => {}
    }
    let mut turn = m.pass(now);
    match event {
        Event::Choose(n) => {
            if let Some(id) = some(m, *n) {
                let more = m.choose(id);
                turn.asks.extend(more.asks);
            }
        }
        // As the panel does it: only what can be moved is taken.
        Event::Take if m.why(Wish::Level).is_none() => {
            m.take();
        }
        Event::Key(key) => m.level_key(*key, &mut turn),
        Event::Grab(touch) => {
            m.grab(*touch, &mut turn);
        }
        Event::Drag(touch) => m.drag(*touch, &mut turn),
        Event::Keep => m.keep(&mut turn),
        Event::GiveBack => m.give_back(&mut turn),
        Event::Aim(by) => {
            m.take_aim();
            m.move_aim(*by);
        }
        Event::Look(by) => m.move_look(*by),
        _ => {}
    }
    turn
}

/// What must be true at any moment.
fn is_consistent(m: &Model, told: &State) -> Result<(), TestCaseError> {
    // audio.list.here
    for (i, a) in m.things.iter().enumerate() {
        for b in &m.things[i + 1..] {
            prop_assert!(a.id != b.id, "two rows have one number");
            prop_assert!(a.told.kind != b.told.kind || a.told.key != b.told.key);
        }
        prop_assert!(m.service == Service::New || told.things.contains(&a.told));
    }
    if m.service != Service::New {
        prop_assert_eq!(m.things.len(), told.things.len());
    }
    // audio.list.order
    let rank = |id| {
        let kind = match m.kind(id).unwrap() {
            Kind::Output => 0,
            Kind::Microphone => 1,
            Kind::Program => 2,
        };
        (kind, kind != 2 && !m.is_used(id), id.0)
    };
    let order: Vec<_> = m.things.iter().map(|it| rank(it.id)).collect();
    prop_assert!(order.is_sorted(), "the rows are out of order");
    // audio.list.chosen
    prop_assert_eq!(m.this().is_some(), !m.things.is_empty());
    prop_assert_eq!(m.this().is_some(), m.chosen.is_some());
    // audio.level.other
    if let Some(hand) = m.hand {
        prop_assert_eq!(Some(hand.id), m.chosen);
        prop_assert!(hand.level <= 100 || !hand.moved);
        prop_assert!(hand.typed.is_none_or(|typed| typed <= 100));
        prop_assert!(!m.is_deaf());
    }
    prop_assert!(m.aim.is_none() || m.kind(m.chosen.unwrap()) == Some(Kind::Program));
    if let Some(Goes::To(id)) = m.aim {
        prop_assert!(m.kind(id) == Some(Kind::Output));
    }
    for thing in &m.things {
        let id = thing.id;
        // audio.level.unknown
        let known = level::known(thing.told.level);
        if known.is_none() && m.wait(id).is_none() && !m.is_held(id) {
            prop_assert_eq!(m.level(id), None);
        }
        if let End::Level(Some(0)) = m.end(thing) {
            prop_assert!(known == Some(0) || m.is_held(id));
        }
        // audio.level.one
        prop_assert!(m.waits.iter().filter(|it| it.id == id).count() <= 1);
        // audio.mute.apart
        if thing.told.kind != Kind::Microphone && m.end(thing) == End::Muted {
            prop_assert_eq!(thing.told.muted, Some(true));
        }
        // audio.mic.known
        if thing.told.kind == Kind::Microphone && m.gate(id) == Gate::Shut {
            prop_assert_eq!(thing.told.muted, Some(true));
            prop_assert!(m.unsure_gates.iter().all(|unsure| unsure.id != id));
        }
    }
    if m.is_open() == Some(false) {
        let mut all = m
            .things
            .iter()
            .filter(|it| it.told.kind == Kind::Microphone);
        prop_assert!(all.all(|it| it.told.muted == Some(true)));
    }
    // audio.mic.shut
    if m.stage() == Stage::Things && !m.is_deaf() && m.is_to_shut() {
        let shuts = m.turning.is_some_and(|it| !it.open);
        prop_assert!(m.why(Wish::Gate).is_none() || shuts);
    }
    // audio.ask.end
    let (now, longest) = (m.now.ms, ANSWER_MS.max(SHOW_MS));
    let ends = |until: u64, most: u64| until > now && until <= now + most;
    prop_assert!(m.errand.as_ref().is_none_or(|it| ends(it.until, longest)));
    prop_assert!(m.turning.is_none_or(|it| ends(it.until, longest)));
    prop_assert!(m.reading.is_none_or(|it| ends(it.until, READ_MS)));
    prop_assert!(m.waits.iter().all(|it| ends(it.until, longest)));
    prop_assert!(m.heard.is_none_or(|it| ends(it.until, HEARD_MS)));
    if let Service::Lost(until) = m.service {
        prop_assert!(ends(until, LOST_MS));
    }
    // After a call nothing is due any more: it would be called again and again.
    prop_assert!(m.due().is_none_or(|due| due > now));
    let mut later = m.clone();
    later.pass(m.now);
    prop_assert_eq!(
        &later,
        m,
        "a second call at the same moment changes something"
    );
    // audio.seats.seen
    let beside = m.beside();
    let marked = m.look.and_then(|id| beside.iter().position(|it| *it == id));
    let seen = window(beside.len(), m.from, marked);
    prop_assert!(seen.shown <= SEATS);
    prop_assert_eq!(seen.from + seen.shown + seen.after, beside.len());
    if let Some(at) = marked {
        prop_assert!((seen.from..seen.from + seen.shown).contains(&at));
    }
    Ok(())
}

/// What may be asked at all, by the record as it is after the request.
fn is_allowed(m: &Model, before: &Model, event: &Event, ask: &Ask) -> Result<(), TestCaseError> {
    let about = m.things.iter().find(|it| it.told.key == ask.key);
    match &ask.want {
        // audio.level.range, audio.mute.moves
        Want::Level { to, muted } => {
            prop_assert!(*to <= 100);
            prop_assert!(m.whole);
            let about = about.expect("a level is about something");
            if about.told.kind == Kind::Microphone {
                prop_assert_eq!(*muted, None, "a level would open a microphone");
            }
        }
        Want::Step(_) => prop_assert!(!m.whole),
        // audio.mic.open
        Want::Open => {
            prop_assert!(matches!(event, Event::Wish(10)));
            prop_assert_eq!(about.map(|it| it.id), m.microphone);
            prop_assert_eq!(before.gates(Gate::Open), vec![]);
        }
        Want::Mute(_) => {
            let kind = about.map(|it| it.told.kind);
            prop_assert!(kind.is_some() && kind != Some(Kind::Microphone));
        }
        // audio.ask.one
        Want::Use | Want::Send(_) | Want::Set(..) => {
            prop_assert_eq!(m.errand.as_ref().map(|it| it.ask), Some(ask.number));
            prop_assert!(before.errand.as_ref().is_none_or(|it| it.until <= m.now.ms));
        }
        Want::Shut | Want::Read => prop_assert!(ask.key.is_empty()),
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2500))]

    #[test]
    fn whatever_happens_the_record_makes_sense(events in events()) {
        let mut m = Model::new(at(0));
        let mut told = state(Vec::new(), "", "");
        let mut last: Option<Ask> = None;
        let mut ms = 0;
        for (wait, event) in &events {
            ms += wait;
            let now = at(ms);
            let before = m.clone();
            let turn = run(&mut m, now, event, &mut told, &last);
            is_consistent(&m, &told).map_err(|e| {
                TestCaseError::fail(format!("after {event:?}: {e}"))
            })?;
            for ask in &turn.asks {
                is_allowed(&m, &before, event, ask).map_err(|e| {
                    TestCaseError::fail(format!("{ask:?} after {event:?}: {e}"))
                })?;
                last = Some(ask.clone());
            }
            // audio.level.hand
            if let (Event::News(_), Some(hand)) = (event, before.hand)
                && m.is_held(hand.id)
            {
                let now = m.hand.unwrap();
                let follows = !hand.moved && now.level == now.was;
                prop_assert!(now.level == hand.level || follows);
                prop_assert_eq!(m.hand.unwrap().typed, hand.typed);
            }
            // audio.level.typed
            if let Event::Key(LevelKey::Digit(_) | LevelKey::Back) = event {
                prop_assert_eq!(m.waits.len(), before.waits.iter().filter(|it| it.until > now.ms).count());
            }
            // audio.ask.offered, audio.keys.guard
            if let Event::Wish(n) = event {
                let wish = WISHES[*n];
                let mut then = before.clone();
                then.pass(now);
                let guarded = now.ms < then.guard;
                let harmless = matches!(wish, Wish::Read | Wish::Check | Wish::Mixer);
                let shuts = wish == Wish::Gate && then.is_to_shut();
                let why = then.why(wish);
                if guarded && !harmless && !shuts {
                    prop_assert_eq!(said(&turn), Some(&Word::Why(Why::JustChanged)));
                    prop_assert!(turn.asks.is_empty());
                } else if let Some(why) = why {
                    prop_assert_eq!(said(&turn), Some(&Word::Why(why)));
                    prop_assert!(turn.asks.is_empty());
                } else {
                    let panel = matches!(
                        wish,
                        Wish::Level | Wish::Send | Wish::Bluetooth | Wish::Mixer
                    );
                    // From what was typed a step can lead to the level that is set.
                    let typed = then.hand.is_some_and(|it| it.typed.is_some());
                    let follows = !turn.asks.is_empty()
                        || typed && m.hand != then.hand
                        || !turn.says.is_empty()
                        || m.waits != then.waits;
                    prop_assert!(panel || follows, "{wish:?} did nothing");
                }
            }
            // audio.ask.one, for the errand itself
            if let (Some(old), Some(new)) = (&before.errand, &m.errand) {
                let answered = matches!(event, Event::Obey | Event::Answer(..));
                prop_assert!(old.ask == new.ask || answered || old.until <= now.ms);
            }
        }
        // audio.ask.end: once nobody answers.
        m.pass(at(ms + ANSWER_MS + READ_MS + SHOW_MS));
        prop_assert!(m.errand.is_none() && m.turning.is_none() && m.reading.is_none());
        prop_assert!(m.waits.is_empty() && m.heard.is_none());
        prop_assert_eq!(m.due(), None);
    }

    /// `audio.level.one`: whatever the hand does and however slow the daemon is, the last
    /// level that was wanted is the last one that is asked for.
    #[test]
    fn the_last_level_wins(moves in proptest::collection::vec((a_key(), any::<bool>()), 1..40)) {
        let mut m = panel();
        m.take();
        let mut open: Option<Ask> = None;
        let mut last = 60;
        let note = |turn: Turn, open: &mut Option<Ask>, last: &mut u32| {
            for ask in turn.asks {
                prop_assert!(open.is_none(), "two are on their way");
                if let Want::Level { to, .. } = ask.want {
                    *last = to;
                }
                *open = Some(ask);
            }
            Ok(())
        };
        for (step, answers) in moves {
            let turn = key(&mut m, step);
            note(turn, &mut open, &mut last)?;
            if answers && let Some(ask) = open.take() {
                let turn = m.hear(at(0), &answer(ask.number, Reply::Done));
                note(turn, &mut open, &mut last)?;
            }
        }
        let hand = m.hand.unwrap();
        let wanted = hand.typed.unwrap_or(hand.level);
        let turn = keep(&mut m);
        note(turn, &mut open, &mut last)?;
        while let Some(ask) = open.take() {
            let turn = m.hear(at(0), &answer(ask.number, Reply::Done));
            note(turn, &mut open, &mut last)?;
        }
        prop_assert_eq!(last, wanted);
    }

    /// `audio.level.step`, `audio.level.range`
    #[test]
    fn a_step_goes_the_right_way(from in 0..500u32, by in 0..200u32) {
        prop_assert!(level::louder(from, by) >= from);
        prop_assert!(level::louder(from, by) <= from.max(100));
        prop_assert!(level::quieter(from, by) <= from);
        prop_assert!(level::quieter(from, by) <= 100);
    }

    /// `audio.level.typed`
    #[test]
    fn digits_make_a_level(digits in proptest::collection::vec(0..12u32, 1..9)) {
        let mut typed = None;
        for digit in digits {
            typed = Some(level::typed(typed, digit));
            prop_assert!(typed.unwrap() <= 100);
        }
        for _ in 0..3 {
            typed = level::shorter(typed);
        }
        prop_assert_eq!(typed, None);
    }

    /// `audio.seats.seen`
    #[test]
    fn the_marked_one_has_a_seat(count in 0..60usize, from in 0..80usize, at in proptest::option::of(0..60usize)) {
        let seen = window(count, from, at);
        prop_assert_eq!(seen.from + seen.shown + seen.after, count);
        prop_assert_eq!(seen.shown, count.min(SEATS));
        if let Some(at) = at.filter(|at| *at < count) {
            prop_assert!((seen.from..seen.from + seen.shown).contains(&at));
        }
    }
}
