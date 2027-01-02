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
use audio_core::hand::{AWAY, BESIDE, Hand, LevelKey, Mutes, NEAR, Touch};
use audio_core::level::{self, LEAP};
use audio_core::model::{
    ANSWER_MS, Doing, Goes, HEARD_MS, LOST_MS, Model, READ_MS, SHOW_MS, Service,
};
use audio_core::news::Turn;
use audio_core::seam::*;
use audio_core::seats::{SEATS, window};
use audio_core::show::{End, Stage, Why, Word};
use audio_core::twin::{Twin, called};
use audio_core::wish::{Walk, Wish};
use common::*;
use proptest::prelude::*;

const WISHES: [Wish; 19] = [
    Wish::Use,
    Wish::Level,
    Wish::Send,
    Wish::Quieter,
    Wish::Louder,
    Wish::Mute,
    Wish::Bluetooth,
    Wish::Music,
    Wish::Check,
    Wish::Gate,
    Wish::Read,
    Wish::Set(Setting::Calls, false),
    Wish::Set(Setting::Calls, true),
    Wish::Set(Setting::Pause, false),
    Wish::Set(Setting::Pause, true),
    Wish::Set(Setting::MuteBluetooth, false),
    Wish::Set(Setting::MuteBluetooth, true),
    Wish::Set(Setting::MuteUnplugged, false),
    Wish::Set(Setting::MuteUnplugged, true),
];

#[derive(Debug, Clone)]
enum Event {
    News(News),
    /// Somebody else sets the level of what the page is about.
    Others(i64),
    /// The daemon shows what was asked last as done.
    Obey,
    /// An answer to one of the last requests.
    Answer(u32, Reply),
    Wish(usize),
    Choose(usize),
    Take,
    Key(LevelKey),
    Grab(Option<Touch>),
    /// So far beside the bright wave.
    GrabBeside(i64),
    Drag(Option<Touch>),
    Keep,
    LetGo,
    /// The page with the level is covered while the button is down.
    Page,
    GiveBack,
    Aim(Walk),
    SendAim,
    Pull(usize, usize),
    Look(Walk),
    /// Empty sockets are to be listed, or not.
    Sockets(bool),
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

/// Whether it is a socket with nothing in it.
fn a_plug() -> impl Strategy<Value = bool> {
    proptest::bool::weighted(0.2)
}

/// Any of the things there can be, each as it may be.
fn a_state() -> impl Strategy<Value = State> {
    let one = || {
        let more = (0..5usize, 0..4usize, 0..8u8);
        (any::<[bool; 6]>(), a_level(), a_mute(), more, a_plug())
    };
    let things = proptest::collection::vec(one(), 9);
    let used = (0..5usize, 0..4usize);
    let settings = any::<[Option<bool>; 4]>();
    (things, used, settings, 0..10u8).prop_map(|(facts, (out, mic), settings, whole)| {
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
        let microphones = ["Desk", "Buds ear", "Pods ear", ""];
        let mut things = Vec::new();
        for (mut told, (is, level, muted, (at, hears, does), empty)) in all.into_iter().zip(facts) {
            let [here, _, plays, paused, call, kept] = is;
            if !here {
                continue;
            }
            told.level = level;
            told.muted = muted;
            let key = |name: &str| (!name.is_empty()).then(|| text(&format!("key {name}")));
            if told.kind == Kind::Program {
                // One in eight does nothing but listen, whatever it is, and one both.
                told.plays = does != 0 && (told.plays || plays);
                told.listens = does < 2 || told.listens;
                told.hears = key(microphones[hears]).filter(|_| told.listens);
                match does {
                    7 => told.name = Vec::new(),
                    // Two of one name, and perhaps of one title.
                    6 => told.name = text("Web"),
                    5 => (told.name, told.full) = (text("Web"), text("Tides")),
                    // Called as something of the panel is.
                    4 => told.name = text("Programs"),
                    3 => told.name = text("Sound"),
                    _ => {}
                }
                told.paused = paused;
                told.at = key(outputs[at]);
                told.goal = kept.then(|| Goal {
                    key: text(&format!("key {}", outputs[3 - at.min(3)])),
                    name: text(outputs[3 - at.min(3)]),
                });
            } else {
                told.call = call && told.pair.is_some();
                told.empty = empty;
                match does {
                    7 => told.name = text("Microphone"),
                    6 => told.name = text("Sound"),
                    _ => {}
                }
            }
            things.push(told);
        }
        let mut state = state(things, outputs[out], microphones[mic]);
        let [calls, pause, mute_bluetooth, mute_unplugged] = settings;
        state.settings = Settings {
            calls,
            pause,
            mute_bluetooth,
            mute_unplugged,
        };
        state.whole = whole != 0;
        state
    })
}

fn a_touch() -> impl Strategy<Value = Option<Touch>> {
    let level = prop_oneof![3 => 0..=100u32, 1 => prop_oneof![Just(0u32), Just(100)]];
    let touch = (level, prop_oneof![3 => 0..8u32, 1 => 0..60u32]);
    proptest::option::weighted(0.9, touch.prop_map(|(level, off)| Touch { level, off }))
}

fn a_key() -> impl Strategy<Value = LevelKey> {
    prop_oneof![
        5 => any::<[bool; 2]>().prop_map(|[up, fine]| LevelKey::Step { up, fine }),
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
        3 => (-4..=4i64).prop_map(Event::GrabBeside),
        4 => a_touch().prop_map(Event::Drag),
        2 => Just(Event::Keep),
        3 => Just(Event::LetGo),
        1 => Just(Event::Page),
        2 => Just(Event::GiveBack),
        3 => a_walk().prop_map(Event::Aim),
        2 => Just(Event::SendAim),
        1 => (0..9usize, 0..9usize).prop_map(|(a, b)| Event::Pull(a, b)),
        2 => a_walk().prop_map(Event::Look),
        1 => any::<bool>().prop_map(Event::Sockets),
        1 => Just(Event::Open),
        2 => Just(Event::Wait),
    ]
}

/// What can happen to a level that is in the hand. The pointer is where it was, or near there,
/// and others set the level of what the page is about.
fn near_a_level() -> impl Strategy<Value = Event> {
    let places = [0u32, 20, 21, 22, 23, 50, 70, 89, 90, 91, 93, 100];
    let level = prop_oneof![4 => proptest::sample::select(places.to_vec()), 1 => 0..=100u32];
    let off = prop_oneof![9 => Just(0u32), 1 => 20..40u32];
    let touch = (level, off).prop_map(|(level, off)| Some(Touch { level, off }));
    let digit = prop_oneof![Just(0u32), Just(2), Just(7), Just(9)];
    let key = prop_oneof![
        2 => any::<[bool; 2]>().prop_map(|[up, fine]| LevelKey::Step { up, fine }),
        1 => Just(LevelKey::Most),
        3 => digit.prop_map(LevelKey::Digit),
        1 => Just(LevelKey::Back),
    ];
    let wish = prop_oneof![
        2 => Just(Wish::Louder),
        1 => Just(Wish::Quieter),
        2 => Just(Wish::Mute),
        1 => Just(Wish::Use),
        1 => Just(Wish::Set(Setting::Calls, false)),
    ];
    let wish = wish.prop_map(|wish| {
        let at = WISHES.iter().position(|it| *it == wish);
        Event::Wish(at.expect("it is one of them"))
    });
    let reply = prop_oneof![2 => Just(Reply::Done), 1 => Just(Reply::Refused)];
    prop_oneof![
        3 => touch.clone().prop_map(Event::Grab),
        2 => (-4..=4i64).prop_map(Event::GrabBeside),
        6 => touch.prop_map(Event::Drag),
        6 => key.prop_map(Event::Key),
        4 => Just(Event::LetGo),
        1 => Just(Event::Page),
        1 => Just(Event::Keep),
        1 => Just(Event::GiveBack),
        3 => Just(Event::Take),
        3 => wish,
        3 => Just(Event::Obey),
        3 => reply.prop_map(|reply| Event::Answer(0, reply)),
        3 => prop_oneof![0..=30i64, 0..=140i64].prop_map(Event::Others),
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
        (Want::Set(Setting::MuteBluetooth, on), _) => told.settings.mute_bluetooth = Some(*on),
        (Want::Set(Setting::MuteUnplugged, on), _) => told.settings.mute_unplugged = Some(*on),
        _ => {}
    }
}

/// The level that a hand finds when it takes hold: one that it did not move has followed
/// what was told since.
fn found(hand: &Hand) -> u32 {
    if hand.moved { hand.level } else { hand.was }
}

/// What the pointer has done since it took hold, as it is seen from outside.
#[derive(Debug, Clone, Copy)]
struct Hold {
    /// Where it went down.
    down: u32,
    /// Where it is, if that is at a wave. It was not refused there.
    at: Option<u32>,
    /// It has gone 3% or further from there, or away from the waves.
    pulled: bool,
    /// It went down on what an earlier click has left waiting.
    again: bool,
    /// A key had the level since the pointer changed it last.
    keyed: bool,
}

impl Hold {
    /// A key has the level. What was a second click before is none any more.
    fn keyed(self) -> Hold {
        Hold {
            keyed: true,
            again: false,
            ..self
        }
    }

    /// Does letting go set what waits?
    fn sets(self) -> bool {
        (self.pulled || self.again) && !self.keyed
    }

    /// Does letting go set this level, in place of the one that `was` there?
    fn sets_to(self, level: u32, was: u32) -> bool {
        let there = match self.at {
            Some(at) => level.abs_diff(at) <= BESIDE as u32,
            None => level <= was,
        };
        self.sets() && there
    }
}

/// What is heard of a thing, as far as the panel can know: what was asked last, if it is on its
/// way or nothing else was told since. What the pointer holds it has asked for itself.
fn heard(m: &Model, id: ThingId) -> Option<u32> {
    let told = m.told_level(id);
    let Some(wait) = m.wait(id) else {
        return told;
    };
    let holds = m.is_pulled() && m.is_held(id);
    let other = told.filter(|it| wait.told && !holds && *it < wait.sent);
    other.or(Some(wait.sent))
}

/// Did the level in the hand take this key?
fn is_taken(turn: &Turn) -> bool {
    let only = [Why::Ahead, Why::AtMost];
    let refuses = |it: &Word| matches!(it, Word::Why(why) if !only.contains(why));
    !turn.says.iter().any(refuses)
}

/// If something quieter is told after the answer, somebody else has set that.
fn lowered(m: &Model, id: ThingId) -> Option<u32> {
    let wait = m.wait(id).filter(|it| it.said && it.told)?;
    m.told_level(id).filter(|it| *it < wait.sent)
}

/// The hand on the fan, so far beside the bright wave.
fn beside(m: &Model, by: i64) -> Option<Touch> {
    let level = i64::from(level::settable(found(&m.hand?)));
    on((level + by).clamp(0, 100) as u32)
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
        Event::Sockets(on) => return m.show_sockets(now, *on),
        Event::Pull(a, b) => {
            if let (Some(a), Some(b)) = (some(m, *a), some(m, *b)) {
                return m.pull(now, a, b);
            }
        }
        _ => {}
    }
    match event {
        Event::Choose(n) => {
            if let Some(id) = some(m, *n) {
                return m.choose(now, id);
            }
        }
        Event::Take => return m.take(now),
        Event::Key(key) => return m.level_key(now, *key),
        Event::Grab(touch) => return m.grab(now, *touch),
        Event::Drag(touch) => return m.drag(now, *touch),
        Event::Keep => return m.keep(now),
        Event::LetGo => return m.lets_go(now),
        Event::Page => m.ends_hold(),
        Event::GiveBack => return m.give_back(now),
        Event::Aim(by) => {
            m.take_aim();
            m.move_aim(*by);
        }
        Event::Look(by) => m.move_look(*by),
        _ => {}
    }
    m.pass(now)
}

/// What must be true at any moment.
fn is_consistent(m: &Model, told: &State) -> Result<(), TestCaseError> {
    // audio.list.here
    for (i, a) in m.things.iter().enumerate() {
        for b in &m.things[i + 1..] {
            prop_assert!(a.id != b.id, "two rows have one number");
            prop_assert!(a.told.kind != b.told.kind || a.told.key != b.told.key);
        }
        let mut of = told.things.iter().filter(|it| it.key == a.told.key);
        let is = |it: &Told| {
            let name = called(it);
            *it == Told {
                name: it.name.clone(),
                ..a.told.clone()
            } && name == a.told.name
        };
        prop_assert!(m.service == Service::New || of.any(is));
        // audio.name.own
        prop_assert!(!a.told.name.is_empty());
        let same = m.things.iter().filter(|it| it.told.name == a.told.name);
        let mut same: Vec<_> = same.filter(|it| it.id != a.id).collect();
        let own: Vec<_> = (m.taken.iter())
            .filter(|it| it.name == a.told.name)
            .collect();
        prop_assert_eq!(same.is_empty() && own.is_empty(), a.twin == Twin::Alone);
        // That it is a microphone does not tell it from the heading of those.
        let over = own.iter().any(|it| it.over == Some(a.told.kind));
        prop_assert!(!over || a.twin != Twin::Kind);
        same.retain(|b| match (a.twin, b.twin) {
            (Twin::Kind, Twin::Kind) => a.told.kind == b.told.kind,
            (Twin::Link, Twin::Link) => a.told.link == b.told.link,
            (Twin::Full, Twin::Full) => a.told.full == b.told.full,
            (Twin::Number(a), Twin::Number(b)) => a == b,
            _ => true,
        });
        prop_assert!(same.is_empty(), "{:?} and {same:?} look the same", a);
    }
    if m.service != Service::New {
        prop_assert_eq!(m.things.len(), told.things.len());
    }
    // audio.list.empty
    let listed = m.listed();
    for thing in &m.things {
        let open = thing.told.kind == Kind::Microphone && m.gate(thing.id) != Gate::Shut;
        let seen = !thing.told.empty || m.sockets || m.is_used(thing.id) || open;
        prop_assert_eq!(listed.contains(&thing.id), seen);
    }
    // audio.list.order
    let rank = |id| {
        let kind = match m.kind(id).unwrap() {
            Kind::Output => 0,
            Kind::Microphone => 1,
            Kind::Program => 2,
        };
        let used = kind == 2 || m.is_used(id);
        let empty = !used && m.thing(id).unwrap().told.empty;
        (kind, !used, empty, id.0)
    };
    let order: Vec<_> = m.things.iter().map(|it| rank(it.id)).collect();
    prop_assert!(order.is_sorted(), "the rows are out of order");
    // audio.list.chosen
    prop_assert_eq!(m.this().is_some(), !listed.is_empty());
    prop_assert!(m.chosen.is_none_or(|id| listed.contains(&id)));
    // audio.level.other
    if let Some(hand) = m.hand {
        prop_assert_eq!(Some(hand.id), m.chosen);
        prop_assert!(hand.typed.is_none_or(|typed| typed <= 100));
        prop_assert!(!m.is_deaf());
    }
    // audio.choice.here
    if let Some(aim) = m.aim {
        let this = m.this().unwrap();
        prop_assert!(m.whole && this.told.plays, "nothing can be sent");
        prop_assert!(m.goals(this.id).contains(&aim), "{aim:?} is gone");
        prop_assert!(aim != Goes::Away || m.goes(this) == aim);
    }
    if let Some(look) = m.look {
        prop_assert!(m.whole && m.beside().contains(&look), "it has no seat");
    }
    // audio.level.range
    prop_assert!(m.waits.iter().all(|it| it.level <= 100 && it.sent <= 100));
    prop_assert!(m.unsure_levels.iter().all(|it| it.level <= 100));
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

/// What may be asked at all, by the record as it is after the request. `before` is the
/// record just before what happened, but at the same moment.
fn is_allowed(m: &Model, before: &Model, event: &Event, ask: &Ask) -> Result<(), TestCaseError> {
    let about = m.things.iter().find(|it| it.told.key == ask.key);
    if matches!(event, Event::News(_)) && !ask.key.is_empty() && about.is_none() {
        // It was asked just before the message that its thing has gone.
        return Ok(());
    }
    // audio.lost.grace
    prop_assert!(!matches!(m.service, Service::Lost(_)), "nobody hears it");
    prop_assert!(!m.is_deaf() || ask.want == Want::Read);
    // audio.ask.one: every request is followed.
    let wait = m.waits.iter().find(|it| it.ask == ask.number);
    let errand = m.errand.as_ref().filter(|it| it.ask == ask.number);
    let turning = m.turning.filter(|it| it.ask == ask.number);
    let reading = m.reading.filter(|it| it.ask == ask.number);
    let all = [
        wait.is_some(),
        errand.is_some(),
        turning.is_some(),
        reading.is_some(),
    ];
    prop_assert_eq!(all.iter().filter(|it| **it).count(), 1, "nobody follows it");
    let answered = matches!(event, Event::Obey | Event::Answer(..));
    if let Some(wait) = wait {
        let earlier = before.wait(wait.id);
        // Or time has passed, and it is the same one: nobody answered the one before.
        let free = earlier.is_none_or(|it| it.said || it.ask == ask.number);
        prop_assert!(answered || free, "two at once");
    }
    if errand.is_some() {
        prop_assert!(before.errand.is_none());
    }
    // audio.keys.guard, for the hand.
    if matches!(
        event,
        Event::Take | Event::Key(_) | Event::Grab(_) | Event::Keep | Event::LetGo
    ) {
        prop_assert!(before.guard <= m.now.ms, "something has just changed");
    }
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
            prop_assert!(matches!(event, Event::Wish(n) if WISHES[*n] == Wish::Gate));
            prop_assert_eq!(about.map(|it| it.id), m.microphone);
            prop_assert_eq!(before.gates(Gate::Open), vec![]);
        }
        Want::Mute(_) => {
            let kind = about.map(|it| it.told.kind);
            prop_assert!(kind.is_some() && kind != Some(Kind::Microphone));
            let after = wait.is_some_and(|it| it.mutes == Mutes::Now);
            prop_assert!(errand.is_some() || after);
        }
        Want::Send(Some(to)) => {
            let mut all = m.things.iter().map(|it| &it.told);
            let to = all.find(|it| it.key == *to).map(|it| it.kind);
            prop_assert_eq!(to, Some(Kind::Output));
            let sent = m
                .things
                .iter()
                .find(|it| Want::Send(Some(it.told.key.clone())) == ask.want);
            let empty = sent.is_some_and(|it| it.told.empty && !m.is_used(it.id));
            prop_assert!(!empty, "it would be heard nowhere");
        }
        Want::Use | Want::Send(None) | Want::Set(..) => prop_assert!(errand.is_some()),
        Want::Shut | Want::Read => prop_assert!(ask.key.is_empty()),
    }
    Ok(())
}

/// What is said has to be about something, and possible. `before`: it may be about what
/// was there until now.
fn is_sensible(m: &Model, before: &Model, word: &Word) -> Result<(), TestCaseError> {
    let here = |name: &audio_core::text::Text| {
        let things = before.things.iter().chain(&m.things);
        let mut all = things.map(|it| &it.told);
        all.any(|it| it.kind == Kind::Microphone && it.name == *name)
    };
    match word {
        // audio.mic.named
        Word::Opened(name, _)
        | Word::Shut(name, _)
        | Word::GateRefused(name, _)
        | Word::GateUnsure(name, _)
        | Word::GateIs(name, _) => prop_assert!(here(name), "{word:?} of nobody"),
        // audio.level.range
        Word::LevelUnsure(_, level) => prop_assert!(*level <= 100),
        _ => {}
    }
    Ok(())
}

/// `audio.mic.known`: only if the panel itself knows a microphone to be shut, it says so
/// beside its level. `turn` is what followed from one message.
fn is_known_shut(m: &Model, turn: &Turn) -> Result<(), TestCaseError> {
    for word in &turn.says {
        if let Word::LevelIs { name, gate, .. } = word
            && *gate == Some(Gate::Shut)
        {
            let mut all = m.things.iter();
            let one = all.find(|it| it.told.kind == Kind::Microphone && it.told.name == *name);
            prop_assert!(one.is_none_or(|it| m.gate(it.id) == Gate::Shut), "{word:?}");
        }
    }
    Ok(())
}

/// How loud something is at first: by a daemon that is whole, or by today's, which cuts
/// at 100.
fn a_loudness() -> impl Strategy<Value = (bool, i64, bool)> {
    let level = prop_oneof![4 => 0..=100i64, 1 => 101..=400i64];
    (any::<bool>(), level, any::<bool>()).prop_map(|(whole, level, muted)| {
        (whole, if whole { level } else { level.min(100) }, muted)
    })
}

/// What the hand does with a level.
#[derive(Debug, Clone)]
enum Move {
    Key(LevelKey),
    Grab(Option<Touch>),
    Drag(Option<Touch>),
    /// Gives it back, and takes it anew.
    Again,
}

fn a_move() -> impl Strategy<Value = Move> {
    prop_oneof![
        6 => a_key().prop_map(Move::Key),
        2 => a_touch().prop_map(Move::Grab),
        3 => a_touch().prop_map(Move::Drag),
        1 => Just(Move::Again),
    ]
}

/// A daemon that does what it is asked, some time.
struct Slow {
    state: State,
    ask: Option<Ask>,
    /// The time, in milliseconds.
    ms: u64,
}

impl Slow {
    /// Does it now, and tells the panel of it before or only much later.
    fn does(&mut self, m: &mut Model, tells: bool) -> Turn {
        let Some(ask) = self.ask.take() else {
            return Turn::nothing();
        };
        obey(&mut self.state, &ask);
        if tells {
            let turn = tell(m, self.ms, self.state.clone());
            assert!(turn.asks.is_empty());
        }
        m.hear(at(self.ms), &answer(ask.number, Reply::Done))
    }

    /// Nobody ever hears whether it was done. Only for a mute after its step, and only if
    /// something else is wanted by then: else nobody knows what holds.
    fn is_silent(&mut self, m: &mut Model) -> Option<Turn> {
        let ask = self
            .ask
            .take_if(|it| it.want == Want::Mute(true) && m.waits.iter().any(|wait| wait.again))?;
        obey(&mut self.state, &ask);
        self.ms += ANSWER_MS;
        Some(m.pass(at(self.ms)))
    }
}

const MICROPHONES: [&str; 2] = ["Desk", "Buds ear"];

/// What the panel, the daemon or somebody else does.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// A key: the switch, F5, Alt K, Alt O, or a level.
    Wish(Wish),
    /// Another page. The third is no microphone.
    Choose(usize),
    /// The daemon comes to the next request.
    Does(Done),
    /// Something that is on its way arrives: an answer, a state, or both.
    Arrives(usize),
    /// Everything is told as it is.
    Tells,
    /// The same, but it is long on its way.
    Reads,
    /// Somebody else opens or shuts a microphone,
    Elsewhere(usize, bool),
    /// uses another one,
    Uses(usize),
    /// or takes one away, or brings it, open or shut.
    Moves(usize, bool),
    /// Nobody can tell any more how it stands, or somebody can again.
    Hides(usize),
    /// The daemon is gone. What it was asked may be done all the same.
    Down(bool),
    Wait(u64),
}

/// How it does something.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Done {
    /// And tells of it.
    Told,
    /// And answers, but does not tell.
    Untold,
    /// It says so, but it is not true. What it told since it was asked, if anything,
    /// has to be true at its word: see the table of requests in `SPECS.md`.
    Wrongly,
    /// Nobody hears whether it did, and it did (`true`) or not.
    Silently(bool),
    Refused,
}

fn a_step() -> impl Strategy<Value = Step> {
    let wait = prop_oneof![Just(700u64), Just(2000), Just(5000), Just(10_000)];
    let which = || 0..2usize;
    prop_oneof![
        5 => Just(Step::Wish(Wish::Gate)),
        2 => Just(Step::Wish(Wish::Read)),
        2 => Just(Step::Wish(Wish::Check)),
        1 => Just(Step::Wish(Wish::Use)),
        1 => Just(Step::Wish(Wish::Quieter)),
        1 => Just(Step::Wish(Wish::Louder)),
        2 => (0..3usize).prop_map(Step::Choose),
        8 => prop_oneof![
            Just(Done::Told),
            Just(Done::Untold),
            Just(Done::Wrongly),
            any::<bool>().prop_map(Done::Silently),
            Just(Done::Refused),
        ].prop_map(Step::Does),
        8 => (0..3usize).prop_map(Step::Arrives),
        1 => Just(Step::Tells),
        1 => Just(Step::Reads),
        1 => (which(), any::<bool>()).prop_map(|(at, open)| Step::Elsewhere(at, open)),
        1 => which().prop_map(Step::Uses),
        1 => (which(), any::<bool>()).prop_map(|(at, open)| Step::Moves(at, open)),
        1 => which().prop_map(Step::Hides),
        1 => any::<bool>().prop_map(Step::Down),
        2 => wait.prop_map(Step::Wait),
    ]
}

/// The microphones as they really are.
#[derive(Debug, Clone, Copy)]
struct Real {
    here: [bool; 2],
    open: [bool; 2],
    known: [bool; 2],
    level: [i64; 2],
    used: Option<usize>,
}

/// What is on its way: an answer, a state that is told before it, or one of them.
type Sent = (Option<(u32, Reply)>, Option<Real>);

/// A daemon that has them.
struct Truth {
    /// One that is not whole knows only the microphone in use, and opens whichever that is.
    whole: bool,
    real: Real,
    /// What it was asked, and whether anybody still hears the answer.
    asked: Vec<(Ask, bool)>,
    sent: Vec<Sent>,
    /// It has told how it is since the microphones were to be shut.
    told: bool,
}

impl Truth {
    fn new(whole: bool) -> Self {
        let real = Real {
            here: [true; 2],
            open: [false; 2],
            known: [true; 2],
            level: [50; 2],
            used: Some(0),
        };
        let (asked, sent) = (Vec::new(), Vec::new());
        Self {
            whole,
            real,
            asked,
            sent,
            told: false,
        }
    }

    fn state(&self, real: Real) -> State {
        let mut state = room();
        for (at, name) in MICROPHONES.iter().enumerate() {
            state = with(state, name, |it| {
                it.muted = real.known[at].then_some(!real.open[at]);
                it.level = Some(real.level[at]);
            });
        }
        state.microphone = real
            .used
            .map(|at| text(&format!("key {}", MICROPHONES[at])));
        let away = |at: usize| !real.here[at] || !self.whole && real.used != Some(at);
        if away(0) {
            state = without(state, &["Desk"]);
        }
        if away(1) {
            state = without(state, &["Buds", "Buds ear"]);
        }
        state.whole = self.whole;
        state
    }

    /// Those that the panel can have heard of, and that are open.
    fn open(&self) -> [bool; 2] {
        [0, 1].map(|at| {
            let told = self.whole || self.real.used == Some(at);
            self.real.here[at] && told && self.real.open[at]
        })
    }

    /// Everything is told as it is. What was read before and is still on its way is not
    /// told after that: states come in their order.
    fn tells(&mut self, m: &mut Model, ms: u64) -> Turn {
        for (_, state) in &mut self.sent {
            *state = state.map(|_| self.real);
        }
        self.told = true;
        tell(m, ms, self.state(self.real))
    }

    fn step(&mut self, m: &mut Model, ms: &mut u64, step: Step) -> Turn {
        match step {
            Step::Wish(wish) => return m.wish(at(*ms), wish),
            Step::Choose(at) => {
                let name = ["Desk", "Buds ear", "Box"][at];
                let found = m.things.iter().find(|it| it.told.name == text(name));
                if let Some(id) = found.map(|it| it.id) {
                    return m.choose(common::at(*ms), id);
                }
            }
            Step::Wait(by) => *ms += by,
            Step::Tells => return self.tells(m, *ms),
            Step::Reads => self.sent.push((None, Some(self.real))),
            Step::Elsewhere(at, open) => {
                self.real.open[at] = open;
                return self.tells(m, *ms);
            }
            Step::Uses(at) => {
                if self.real.here[at] {
                    self.real.used = Some(at);
                }
                return self.tells(m, *ms);
            }
            Step::Moves(at, open) => {
                let real = &mut self.real;
                real.here[at] = !real.here[at];
                real.open[at] = open;
                if !real.used.is_some_and(|it| real.here[it]) {
                    real.used = (0..2).find(|it| real.here[*it]);
                }
                return self.tells(m, *ms);
            }
            Step::Hides(at) => {
                self.real.known[at] = !self.real.known[at];
                return self.tells(m, *ms);
            }
            Step::Down(forgets) => {
                self.sent = Vec::new();
                if forgets {
                    self.asked = Vec::new();
                }
                for (_, heard) in &mut self.asked {
                    *heard = false;
                }
                return m.hear(at(*ms), &News::Down);
            }
            Step::Arrives(n) if n < self.sent.len() => return self.arrives(m, *ms, n),
            Step::Does(how) if !self.asked.is_empty() => return self.does(m, *ms, how),
            _ => {}
        }
        m.pass(at(*ms))
    }

    fn arrives(&mut self, m: &mut Model, ms: u64, n: usize) -> Turn {
        let (reply, state) = self.sent.remove(n);
        let mut turn = Turn::nothing();
        if let Some(real) = state {
            for (_, older) in &mut self.sent[..n] {
                *older = older.map(|_| real);
            }
            // One that the panel does not wait for is news like any other.
            let ask = reply.map(|(ask, _)| ask);
            self.told |= ask.is_none() || m.reading.map(|it| it.ask) != ask;
            turn = tell(m, ms, self.state(real));
        }
        if let Some((ask, reply)) = reply {
            let more = m.hear(at(ms), &answer(ask, reply));
            turn.says.extend(more.says);
            turn.asks.extend(more.asks);
        }
        turn
    }

    fn does(&mut self, m: &mut Model, ms: u64, how: Done) -> Turn {
        let (ask, heard) = self.asked.remove(0);
        if ask.want == Want::Read {
            if heard {
                let reply = Some((ask.number, Reply::Done));
                self.sent.push((reply, Some(self.real)));
            }
            return m.pass(at(ms));
        }
        // It does not say so wrongly while a state is on its way that the panel takes for
        // news: nobody could tell.
        let read = m.reading.map(|it| it.ask);
        let mut sent = self.sent.iter();
        let news = sent.any(|(reply, state)| {
            state.is_some() && reply.is_none_or(|(ask, _)| Some(ask) != read)
        });
        let wrongly = how == Done::Wrongly && !self.told && !news;
        let mut done = !matches!(how, Done::Refused | Done::Silently(false));
        if done && !wrongly {
            done = self.is_done(&ask);
        }
        let reply = match how {
            Done::Silently(_) => Reply::Unknown,
            _ if done => Reply::Done,
            _ => Reply::Refused,
        };
        if heard {
            self.sent.push((Some((ask.number, reply)), None));
        }
        match how {
            Done::Told => self.tells(m, ms),
            _ => m.pass(at(ms)),
        }
    }

    /// Does it, if it can.
    fn is_done(&mut self, ask: &Ask) -> bool {
        let real = &mut self.real;
        let named = MICROPHONES.map(|name| text(&format!("key {name}")));
        let named = named.iter().position(|key| *key == ask.key);
        let used = real.used;
        match ask.want {
            Want::Open => {
                let hit = used.filter(|_| !self.whole || used == named);
                if let Some(at) = hit {
                    real.open[at] = true;
                }
                hit.is_some()
            }
            Want::Shut => {
                for (at, open) in real.open.iter_mut().enumerate() {
                    *open &= !self.whole && used != Some(at);
                }
                true
            }
            Want::Use => {
                let new = named.filter(|at| real.here[*at]);
                if let Some(at) = new {
                    // All of them: the new one, and the one before.
                    real.open = [false; 2];
                    real.used = Some(at);
                }
                new.is_some()
            }
            Want::Level { to, .. } => {
                if let Some(at) = named {
                    real.level[at] = i64::from(to);
                }
                named.is_some()
            }
            Want::Step(_) => false,
            ref other => panic!("{other:?} was asked for"),
        }
    }

    /// Whether a word calls a microphone shut that is open, or says that none was opened
    /// before that is known.
    fn is_wrong(&self, word: &Word) -> bool {
        let open = self.open();
        let one = |name: &audio_core::text::Text| {
            let mut all = MICROPHONES.iter().zip(open);
            all.any(|(it, open)| open && *name == text(it))
        };
        match word {
            Word::Shut(..) | Word::MusicBack(false) => open != [false; 2],
            Word::GateIs(name, false) | Word::ShutElsewhere(name) => one(name),
            // It may still open one.
            Word::NothingOpened => self.asked.iter().any(|it| it.0.want == Want::Open),
            Word::ListensWith {
                name, open: false, ..
            } => one(name),
            Word::LevelIs { name, gate, .. } => *gate == Some(Gate::Shut) && one(name),
            // Its microphone is named by the headset.
            Word::Came(_, true) => open[1],
            _ => false,
        }
    }
}

/// Every promise of the record, after each of these events.
fn makes_sense(
    mut m: Model,
    mut told: State,
    events: &[(u64, Event)],
) -> Result<(), TestCaseError> {
    let mut last: Option<Ask> = None;
    let mut meant: Vec<(ThingId, u32)> = Vec::new();
    // The pointer on the waves, and the level that a click has left waiting.
    let (mut hold, mut click) = (None::<Hold>, None::<u32>);
    let mut ms = 0;
    for (wait, event) in events {
        ms += wait;
        let now = at(ms);
        let before = m.clone();
        let event = &match event {
            Event::GrabBeside(by) => Event::Grab(beside(&m, *by)),
            Event::Others(level) => {
                let mut state = told.clone();
                let key = m.this().map(|it| it.told.key.clone());
                let mut things = state.things.iter_mut();
                if let Some(it) = things.find(|it| Some(&it.key) == key.as_ref()) {
                    it.level = Some(*level);
                }
                Event::News(News::Told(state))
            }
            event => event.clone(),
        };
        let turn = run(&mut m, now, event, &mut told, &last);
        is_consistent(&m, &told)
            .map_err(|e| TestCaseError::fail(format!("after {event:?}: {e}")))?;
        for word in &turn.says {
            is_sensible(&m, &before, word)?;
        }
        // To obey is two messages: the second can open what was shut after the first.
        if !matches!(event, Event::Obey) {
            is_known_shut(&m, &turn)?;
        }
        let mut then = before.clone();
        let passes = then.pass(now);
        // What Enter, a second click or the end of a pull has set is meant, and what was
        // there before. It may only be asked for later, and so may anything quieter by then.
        if let Some(hand) = then.hand.filter(|it| !m.is_held(it.id)) {
            meant.retain(|it| it.0 != hand.id);
            let level = m.wait(hand.id).map_or(0, |it| it.level);
            let sets = match event {
                Event::Keep => true,
                Event::LetGo => hold.is_some_and(|it| it.sets_to(level, hand.was)),
                _ => false,
            };
            if sets || level <= level::settable(hand.was) {
                meant.push((hand.id, level));
            }
        }
        for ask in &turn.asks {
            is_allowed(&m, &then, event, ask)
                .map_err(|e| TestCaseError::fail(format!("{ask:?} after {event:?}: {e}")))?;
            // audio.level.leap, for everything that is ever asked: nothing but the four that
            // are named above makes a jump of it.
            let of_mute = matches!(ask.want, Want::Mute(_));
            let mut waits = m.waits.iter().filter(|_| !of_mute);
            if let Some(wait) = waits.find(|it| it.ask == ask.number) {
                let (to, id) = (wait.sent, wait.id);
                let last = heard(&then, id).unwrap();
                let is_meant = meant.iter().any(|it| it.0 == id && to <= it.1);
                meant.retain(|it| it.0 != id);
                prop_assert!(is_meant || to <= last + LEAP, "{last} to {to}: {ask:?}");
            }
            last = Some(ask.clone());
        }
        // audio.level.range: above 100% is only what something else has told. No key and no
        // pointer leads there.
        if let Some(hand) = m.hand.filter(|it| it.level > 100) {
            let was = then.hand.filter(|it| it.id == hand.id).map(|it| it.level);
            let is_told = m.told_level(hand.id) == Some(hand.level);
            prop_assert!(was == Some(hand.level) || is_told, "{was:?}: {hand:?}");
        }
        // audio.level.hand
        if let (Event::News(_), Some(hand)) = (event, before.hand)
            && m.is_held(hand.id)
        {
            let now = m.hand.unwrap();
            let follows = !hand.moved && now.level == now.was;
            // While something waits, the level is the one that is heard. What was in the
            // hand waits itself once it is a jump.
            let heard = Some(now.level) == m.told_level(now.id) && hand.beside.is_none();
            let waits = heard && now.typed.is_some();
            prop_assert!(now.level == hand.level || follows || waits);
            let jumps =
                now.typed == Some(level::settable(hand.level)) && (m.is_leap() || hand.level > 100);
            prop_assert!(now.typed == hand.typed || hand.typed.is_none() && waits && jumps);
            // Nothing in the hand is a jump without a word, but what the pointer holds.
            let set = now.typed.is_none() && now.moved && m.wait(now.id).is_none();
            if let Some(told) = m.told_level(now.id).filter(|_| set && now.beside.is_none()) {
                prop_assert!(now.level <= told + LEAP, "{told}: {now:?}");
            }
        }
        // fan.hand.keeps
        if let (Event::Grab(Some(touch)), Some(hand)) = (event, then.hand)
            && let level = found(&hand)
            && touch.off <= NEAR
            && (touch.level != 100 || level >= 100)
            && (touch.level != 0 || level == 0)
            && touch.level.abs_diff(level::settable(level)) < BESIDE as u32
        {
            prop_assert_eq!(m.hand.map(|it| it.level), Some(level));
            prop_assert_eq!(&turn.asks, &vec![]);
        }
        // audio.level.hold
        let over = |it: &Word| matches!(it, Word::LevelElsewhere { .. });
        let over = turn.says.iter().any(over);
        prop_assert!(!over || then.is_pulled() && m.hand.is_none());
        if let (true, Some(hand)) = (then.is_pulled(), then.hand) {
            prop_assert!(!over || m.wait(hand.id).is_none());
            let same = m.told_level(hand.id) == then.told_level(hand.id);
            let asked = then.wait(hand.id).is_some();
            prop_assert!(!m.is_pulled() || same || asked, "somebody else has set it");
            prop_assert!(!over || !same || asked, "nobody has set it");
        }
        // audio.level.muted
        let quiet = |it: &Word| matches!(it, Word::MutedElsewhere(_));
        let quiet = turn.says.iter().any(quiet);
        prop_assert!(!quiet || m.hand.is_none() && turn.asks.is_empty());
        if let (Event::News(News::Told(_)), Some(hand)) = (event, then.hand)
            && then.service == Service::Well
            && m.is_held(hand.id)
            && m.is_quiet(hand.id)
            && !then.is_quiet(hand.id)
        {
            let wait = then.wait(hand.id).is_some_and(|it| it.silences);
            let errand = then.errand.as_ref().map(|it| it.doing);
            let own = wait || errand == Some(Doing::Muting(hand.id, true));
            let waits = hand.moved || hand.typed.is_some() || then.is_pulled();
            prop_assert!(own || !waits, "somebody else has muted it");
        }
        if let (Event::Drag(_), None) = (event, then.hand) {
            prop_assert_eq!(&turn, &passes, "it holds nothing");
        }
        // audio.level.click, audio.level.typed: letting go sets what the pointer has pulled
        // or clicked twice. What a key has made waits, and so does a first click far away.
        if let (Event::LetGo, Some(hand)) = (event, then.hand)
            && then.is_pulled()
            && now.ms >= then.guard
        {
            let of = hold.expect("the pointer holds it");
            let waits = hand.typed.is_some() && (of.keyed || !of.sets() && then.is_leap());
            prop_assert_eq!(m.is_held(hand.id), waits);
            prop_assert!(
                !waits || turn.asks == passes.asks,
                "nothing has confirmed it"
            );
            prop_assert!(!m.is_pulled());
            click = hand.typed.filter(|_| waits && !of.keyed);
        }
        let steps = matches!(event, Event::Wish(n)
            if matches!(WISHES[*n], Wish::Louder | Wish::Quieter)
                && then.why(WISHES[*n]).is_none());
        // A click that another page or another press ends leaves waiting what it has made.
        let ends = matches!(event, Event::Page | Event::Grab(Some(_))) && then.is_pulled();
        if let (true, Some(of), Some(hand)) = (ends, hold, then.hand) {
            let left = !of.keyed && !of.pulled && then.is_leap();
            click = hand.typed.filter(|_| left);
        }
        match event {
            Event::Grab(Some(touch)) if m.is_pulled() => {
                let near = |it: u32| touch.level.abs_diff(it) < BESIDE as u32;
                let again = !then.is_pulled() && click.is_some_and(near);
                let (down, at) = (touch.level, Some(touch.level));
                hold = Some(Hold {
                    down,
                    at,
                    pulled: false,
                    again,
                    keyed: false,
                });
                click = None;
            }
            // What was refused has pulled nothing. What a key has made is the pointer's only
            // once that has changed it.
            Event::Drag(touch) if is_taken(&turn) => {
                if let Some(of) = &mut hold {
                    let near = touch.filter(|it| it.off <= AWAY).map(|it| it.level);
                    of.at = near;
                    of.pulled |= near.is_none_or(|it| it.abs_diff(of.down) >= BESIDE as u32);
                    let level = |m: &Model| m.hand.map(|it| (it.level, it.typed));
                    of.keyed &= level(&then) == level(&m);
                }
            }
            Event::Key(_) if is_taken(&turn) => {
                click = None;
                hold = hold.map(Hold::keyed);
            }
            Event::Wish(_) if steps && is_taken(&turn) => {
                click = None;
                hold = hold.map(Hold::keyed);
            }
            _ => {}
        }
        hold = hold.filter(|_| m.is_pulled());
        click = click.filter(|_| m.hand.is_some());
        // audio.level.step. From what was typed a step goes from that.
        let typed = then.hand.is_some_and(|it| it.typed.is_some());
        let louder = match event {
            Event::Key(LevelKey::Step { up: true, .. }) => then.hand.map(|it| it.id),
            Event::Wish(n) if WISHES[*n] == Wish::Louder => then.chosen,
            _ => None,
        };
        let louder = louder.filter(|id| !typed && !then.is_quiet(*id));
        if let (Some(id), Some(ask)) = (louder, turn.asks.first())
            && let Want::Level { to, .. } = ask.want
        {
            // What is in the hand goes on from there.
            let hand = then.hand.filter(|it| it.id == id).map(|it| it.level);
            let from = hand.or(lowered(&then, id)).or(then.level(id));
            prop_assert!(from.is_some_and(|it| to > it), "louder made it quieter");
        }
        if let (Event::Drag(_), Some(old), Some(new)) = (event, then.hand, m.hand)
            && level::settable(old.level) == level::settable(new.level)
        {
            prop_assert_eq!(&turn.asks, &vec![], "nothing has moved");
        }
        // fan.hand.reaches
        if let (Event::Drag(Some(touch)), Some(hand)) = (event, m.hand)
            && matches!(touch.level, 0 | 100)
            && touch.off <= AWAY
            && then.is_pulled()
            && turn.says.is_empty()
        {
            let level = hand.typed.unwrap_or(hand.level);
            prop_assert_eq!(level::settable(level), touch.level);
        }
        // audio.level.typed
        if let Event::Key(LevelKey::Digit(_) | LevelKey::Back) = event {
            prop_assert_eq!(
                m.waits.len(),
                before.waits.iter().filter(|it| it.until > now.ms).count()
            );
        }
        // audio.ask.offered, audio.keys.guard
        if let Event::Wish(n) = event {
            let wish = WISHES[*n];
            let guarded = now.ms < then.guard;
            let harmless = matches!(wish, Wish::Read | Wish::Check);
            let shuts = wish == Wish::Gate && then.is_to_shut();
            let why = then.why(wish);
            if guarded && !harmless && !shuts {
                prop_assert_eq!(said(&turn), Some(&Word::Why(Why::JustChanged)));
                prop_assert!(turn.asks.is_empty());
            } else if let Some(why) = why {
                prop_assert_eq!(said(&turn), Some(&Word::Why(why)));
                prop_assert!(turn.asks.is_empty());
            } else {
                let panel = matches!(wish, Wish::Level | Wish::Send | Wish::Bluetooth);
                // From what was typed a step can lead to the level that is set, and one
                // to where it waits.
                let waits = |m: &Model| m.hand.is_some_and(|it| it.typed.is_some());
                let typed = waits(&then) || waits(&m);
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
    // audio.ask.end: once nobody answers. What waited for an answer is asked then, and
    // ends too.
    for _ in 0..12 {
        let Some(due) = m.due() else {
            break;
        };
        m.pass(Now { ms: due, ..m.now });
    }
    prop_assert!(m.errand.is_none() && m.turning.is_none() && m.reading.is_none());
    prop_assert!(m.waits.is_empty() && m.heard.is_none());
    prop_assert_eq!(m.due(), None);
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2500))]

    #[test]
    fn whatever_happens_the_record_makes_sense(events in events()) {
        makes_sense(new_panel(), state(Vec::new(), "", ""), &events)?;
    }

    /// `audio.level.leap`, `audio.level.click`, `audio.level.typed`: the same, for a quiet thing
    /// whose level is in the hand, and for all that can happen to it there. Nothing but Enter, a
    /// second click, the end of a pull, and what was there before sets a jump.
    #[test]
    fn only_what_is_named_sets_a_jump(
        (at, level) in (0..4usize, 0..=70i64),
        events in proptest::collection::vec((0..300u64, near_a_level()), 1..40),
    ) {
        let name = ["Box", "Buds", "Desk", "Radio"][at];
        let told = with(room(), name, |it| it.level = Some(level));
        let mut m = panel_of(told.clone());
        choose(&mut m, name);
        m.take(common::at(0));
        makes_sense(m, told, &events)?;
    }

    /// `audio.level.one`, `audio.level.back`, `audio.ask.one`: whatever the hand does and
    /// however slow the daemon is, there is never more than one request on its way, and in
    /// the end the daemon has what was wanted last.
    #[test]
    fn the_last_level_wins(
        (whole, level, muted) in a_loudness(),
        moves in proptest::collection::vec((a_move(), any::<[bool; 3]>()), 1..40),

        keeps in any::<bool>(),
    ) {
        let mut state = with(room(), "Box", |it| (it.level, it.muted) = (Some(level), Some(muted)));
        state.whole = whole;
        let mut m = panel_of(state.clone());
        let id = id_of(&m, "Box");
        let mut daemon = Slow { state, ask: None, ms: 0 };
        let was = level;
        m.take(at(0));
        let mut asked = false;
        // audio.level.leap: what was asked last, and what the hand has let go.
        let mut last = level;
        let mut meant = None;
        let mut hears = |m: &mut Model, daemon: &mut Slow, turn: Turn| {
            if m.hand.is_none() {
                meant = m.wait(id).map(|it| it.level);
            }
            for ask in turn.asks {
                prop_assert!(daemon.ask.is_none(), "two are on their way");
                asked = true;
                let to = match ask.want {
                    Want::Level { to, .. } => i64::from(to),
                    Want::Step(by) => last + by,
                    _ => last,
                };
                let is_meant = meant.take().is_some_and(|it| to <= i64::from(it));
                prop_assert!(is_meant || to <= last + i64::from(LEAP), "{last} to {to}");
                last = to;
                daemon.ask = Some(ask);
            }
            prop_assert!(m.waits.iter().all(|it| it.level <= 100));
            Ok(())
        };
        for (step, [answers, tells, silent]) in moves {
            let now = at(daemon.ms);
            let turn = match step {
                Move::Key(key) => m.level_key(now, key),
                Move::Grab(touch) => m.grab(now, touch),
                Move::Drag(touch) => m.drag(now, touch),
                Move::Again => {
                    let turn = m.give_back(now);
                    hears(&mut m, &mut daemon, turn)?;
                    m.take(now)
                }
            };
            hears(&mut m, &mut daemon, turn)?;
            let lost = if silent { daemon.is_silent(&mut m) } else { None };
            if let Some(turn) = lost {
                hears(&mut m, &mut daemon, turn)?;
            } else if answers {
                let turn = daemon.does(&mut m, tells);
                hears(&mut m, &mut daemon, turn)?;
            }
        }
        let hand = m.hand.unwrap();
        let wanted = hand.typed.unwrap_or(hand.level);
        let sets = keeps && (hand.moved || wanted != hand.was);
        let now = at(daemon.ms);
        let turn = if keeps { m.keep(now) } else { m.give_back(now) };
        hears(&mut m, &mut daemon, turn)?;
        while daemon.ask.is_some() {
            let turn = daemon.does(&mut m, true);
            hears(&mut m, &mut daemon, turn)?;
        }
        tell(&mut m, daemon.ms, daemon.state.clone());
        let told = &m.thing(id).unwrap().told;
        let now = (level::known(told.level), told.muted);
        let expected = match (sets, asked) {
            (true, _) => (level::settable(wanted), false),
            // What was above 100% comes back to that.
            (false, true) => (level::settable(was as u32), muted),
            (false, false) => (was as u32, muted),
        };
        prop_assert_eq!(now, (Some(expected.0), Some(expected.1)));
        prop_assert_eq!((m.waits.len(), m.unsure_levels.len()), (0, 0));
    }

    /// `audio.mic.known`, `audio.ask.truth`, `audio.ask.doubt`: a daemon that really has two
    /// microphones, but answers late, not at all, or wrongly, and does not always tell what
    /// it has done, while others open and shut them, use them and take them away. None of
    /// them is called shut while it is open, by nothing that is shown or said.
    #[test]
    fn no_open_microphone_is_called_shut(
        whole in proptest::bool::weighted(0.6),
        steps in proptest::collection::vec(a_step(), 1..80),
    ) {
        let mut desk = Truth::new(whole);
        let mut m = panel_of(desk.state(desk.real));
        let mut ms = 0;
        for step in &steps {
            ms += 20;
            let before = m.clone();
            let turn = desk.step(&mut m, &mut ms, *step);
            for word in &turn.says {
                prop_assert!(!desk.is_wrong(word), "after {step:?}: {word:?}");
                is_sensible(&m, &before, word)?;
            }
            is_known_shut(&m, &turn)?;
            for ask in turn.asks {
                if ask.want == Want::Shut {
                    desk.told = false;
                }
                desk.asked.push((ask, true));
            }
            for (name, open) in MICROPHONES.iter().zip(desk.open()) {
                let mut all = m.things.iter().filter(|it| it.told.name == text(name));
                let shut = all.any(|it| m.gate(it.id) == Gate::Shut);
                prop_assert!(!shut || !open, "after {step:?}: {name} is open");
            }
            prop_assert!(m.is_open() != Some(false) || desk.open() == [false; 2]);
        }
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
