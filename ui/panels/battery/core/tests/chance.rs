//! The promises marked P in `../../SPECS.md`, section 4, on random events: daemons that
//! say anything at all, keys at any moment, and any time between them.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod common;

use battery_core::charge::{Guard, Mile, Zone};
use battery_core::clock::{HOUR, MINUTE};
use battery_core::draft::{Draft, Key};
use battery_core::idle::{Hand, MOST, Pair, STEPS, moved, pair, span, total};
use battery_core::levels::{Line, levels_wrong, reserve_wrong};
use battery_core::model::{
    ANSWER_MS, GONE_MS, Kind, Model, PACKS, Page, Row, SHOW_MS, WORK_MS, kind,
};
use battery_core::news::Turn;
use battery_core::past::{GAP, Range, Spot, span_of};
use battery_core::seam::*;
use battery_core::show::{Bottom, Failure, Wish, Word, health};
use battery_core::thin;
use battery_core::used::{Sums, sum};
use common::*;
use proptest::prelude::*;

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
enum Event {
    News(News),
    /// The daemon does what one of the last requests asked, and tells it.
    Does(u32),
    Answer(u32, Reply),
    /// It says that it is at the way of sleeping that was asked for, or at none.
    At(bool),
    /// It answers the oldest thing that waits, as it should.
    Serves(Used),
    Past(u32, Vec<Point>),
    Used(u32, Used),
    Wish(Wish),
    Key(Key, bool),
    Line(Line),
    Handle(bool, Hand),
    Moment,
    App,
    Drag(u32),
    Point(usize),
    PutBack,
    LetGo,
    Save,
    Turn(usize, Page),
    Pack(u32),
    Range(Range),
    Since(Period),
    Open(bool),
    Wait,
    /// The clock on the wall is set by so many minutes.
    Set(i64),
}

fn some<T: std::fmt::Debug + Clone + 'static>(
    value: impl Strategy<Value = T> + 'static,
) -> BoxedStrategy<Option<T>> {
    proptest::option::weighted(0.85, value).boxed()
}

fn one<T: std::fmt::Debug + Clone + 'static>(of: &[T]) -> impl Strategy<Value = T> + use<T> {
    proptest::sample::select(of.to_vec())
}

fn some_mode() -> impl Strategy<Value = Mode> {
    one(&[Mode::Saver, Mode::Balanced, Mode::Performance])
}

fn some_rest() -> impl Strategy<Value = Rest> {
    one(&[Rest::Lock, Rest::Suspend, Rest::Hibernate])
}

fn some_lid() -> impl Strategy<Value = Lid> {
    one(&[
        Lid::System,
        Lid::Nothing,
        Lid::Suspend,
        Lid::Hibernate,
        Lid::Lock,
        Lid::Both,
    ])
}

fn some_limits() -> impl Strategy<Value = Limits> {
    let holds = proptest::option::weighted(0.2, (0..90u32, 40..105u32));
    (any::<bool>(), 0..90u32, 60..104u32, holds).prop_map(|(on, resume, stop, holds)| Limits {
        on,
        resume,
        stop,
        holds,
    })
}

fn some_pack(id: u32) -> impl Strategy<Value = Pack> {
    (
        some(-10..60_000i64),
        some(-10..60_000i64),
        some(0..70_000i64),
        some(some_limits()),
        (any::<bool>(), any::<bool>(), any::<bool>(), any::<bool>()),
        proptest::option::weighted(0.1, one(&[Phase::Draining, Phase::Charging])),
        some(0..3_000u32),
    )
        .prop_map(
            move |(energy, full, new, limits, flags, calibrates, cycles)| Pack {
                energy,
                full,
                new,
                cycles,
                limits,
                once: flags.0 && flags.1,
                paused: flags.0 && flags.2,
                may_pause: flags.1 || flags.3,
                may_calibrate: flags.2 || flags.3,
                calibrates,
                ..pack(id)
            },
        )
}

fn some_level() -> impl Strategy<Value = Level> {
    let does =
        prop_oneof![1 => Just(Does::Keep).boxed(), 2 => some_mode().prop_map(Does::Use).boxed()];
    (any::<bool>(), 0..105u32, does).prop_map(|(on, at, does)| Level { on, at, does })
}

/// Nobody promises that a battery has a part.
fn some_battery() -> impl Strategy<Value = Battery> {
    let packs = prop_oneof![
        6 => some_pack(0).prop_map(|p| vec![p]).boxed(),
        1 => Just(Vec::new()).boxed(),
        2 => (some_pack(0), some_pack(7)).prop_map(|(a, b)| vec![a, b]).boxed(),
        1 => (some_pack(0), some_pack(7), some_pack(3)).prop_map(|(a, b, c)| vec![a, b, c]).boxed(),
    ];
    let outlook = prop_oneof![
        6 => (0..104u32, 0..60_000u32)
            .prop_map(|(target, seconds)| Outlook::Ends { target, seconds }).boxed(),
        4 => (0..60_000u32).prop_map(|seconds| Outlook::Ends { target: 0, seconds }).boxed(),
        2 => (0..200u32).prop_map(|seconds| Outlook::Ends { target: 0, seconds }).boxed(),
        1 => Just(Outlook::Ends { target: 0, seconds: u32::MAX }).boxed(),
        1 => Just(Outlook::Estimating).boxed(),
        1 => Just(Outlook::Nothing).boxed(),
    ];
    // Most are ways that can be: down or up in even parts, some of them bent.
    let step = |(seconds, percent)| Bend { seconds, percent };
    let way = prop_oneof![
        3 => Just(Vec::new()).boxed(),
        3 => (1..400u32, 1..9u32, 1..60usize)
            .prop_map(move |(each, by, count)| {
                let all = (1..=count as u32).map(|n| (n * each, 100u32.saturating_sub(n * by)));
                all.map(step).collect()
            })
            .boxed(),
        2 => proptest::collection::vec((0..60_000u32, 0..104u32), 0..30)
            .prop_map(move |mut all| {
                all.sort();
                let mut charges: Vec<u32> = all.iter().map(|it| it.1).collect();
                charges.sort();
                let both = all.iter().zip(charges.iter().rev());
                both.map(|(it, percent)| step((it.0, *percent))).collect()
            })
            .boxed(),
        1 => proptest::collection::vec((any::<u32>(), 0..104u32), 0..30)
            .prop_map(move |all| all.into_iter().map(step).collect())
            .boxed(),
    ];
    let flow = || {
        prop_oneof![
            12 => -90_000..90_000i64,
            1 => Just(i64::MIN),
            1 => Just(i64::MAX),
            1 => 900_000..1_100_000i64,
            2 => Just(0i64),
        ]
    };
    (
        0..104u32,
        any::<bool>(),
        (some(flow()), some(flow())),
        (outlook, way),
        (-400_000..5_000i64, 0..3i64),
        packs,
        (some_level(), some_level(), any::<bool>()),
    )
        .prop_map(
            |(
                percent,
                plugged,
                (flow, strongest),
                (outlook, way),
                (read, newest),
                packs,
                levels,
            )| {
                Battery {
                    percent,
                    plugged,
                    flow,
                    strongest,
                    outlook,
                    way,
                    read: START + read,
                    newest: START + newest,
                    packs,
                    levels: Levels {
                        low: levels.0,
                        critical: levels.1,
                        full: levels.2,
                    },
                }
            },
        )
}

fn some_told() -> impl Strategy<Value = Told> {
    let tune = || some(any::<bool>());
    let tunes =
        (tune(), tune(), tune(), tune()).prop_map(|(adaptive, trickle, screen, graphics)| Tunes {
            adaptive,
            trickle,
            screen,
            graphics,
        });
    let causes = one(&[Cause::Hot, Cause::Lap, Cause::Other]);
    let some_modes = (
        some_mode(),
        some_mode(),
        any::<bool>(),
        proptest::bool::weighted(0.2),
        proptest::option::weighted(0.2, some_mode()),
        proptest::option::weighted(0.2, causes),
        tunes,
    )
        .prop_map(|(on, picked, follows, stuck, held, limited, tunes)| Modes {
            on,
            picked,
            follows,
            stuck,
            held: held.map(|mode| Hold {
                app: text("Lantern"),
                mode,
            }),
            limited,
            tunes,
        });
    let can = || one(&[Can::Yes, Can::Yes, Can::Asks, Can::No]);
    let some_sleep = (
        (can(), can()),
        proptest::bool::weighted(0.2),
        proptest::bool::weighted(0.2),
        proptest::option::weighted(0.15, some_rest()),
        // Most of them can be.
        some((
            any::<bool>(),
            prop_oneof![9 => 1..21u32, 1 => 0..200u32],
            prop_oneof![9 => 30..301u32, 1 => 0..400u32],
        )),
        proptest::option::weighted(0.25, prop_oneof![9 => 0..90u32, 1 => Just(u32::MAX)]),
        (any::<bool>(), any::<bool>()),
    )
        .prop_map(
            |(can, awake, blocked, doing, reserve, counts, (spared, password))| Sleep {
                suspend: can.0,
                hibernate: can.1,
                awake,
                block: blocked.then(|| Block {
                    app: text("Paper Boat"),
                    why: text("Copying"),
                }),
                doing,
                password: password && doing.is_some(),
                reserve: reserve.map(|(on, at, warn)| Reserve { on, at, warn }),
                counts,
                spared,
            },
        );
    let some_idle = (some_span(), some_span(), any::<bool>(), some_lid()).prop_map(
        |(battery, plugged, same, lid)| Idle {
            same,
            battery,
            plugged,
            lid,
        },
    );
    (
        some(some_battery()),
        some(some_modes),
        some_sleep,
        some(some_idle),
        any::<bool>(),
    )
        .prop_map(|(battery, modes, sleep, idle, dozes)| Told {
            battery,
            modes,
            sleep,
            idle,
            dozes,
        })
}

fn some_span() -> impl Strategy<Value = Span> {
    // One in a hundred cannot be.
    let odd = prop_oneof![99 => 1..=MOST as u32, 1 => any::<u32>()].boxed();
    let minutes = move || prop_oneof![one(&STEPS), Just(0u32), odd.clone()];
    (minutes(), minutes()).prop_map(|(suspend, more)| Span { suspend, more })
}

fn some_time() -> impl Strategy<Value = i64> {
    prop_oneof![0..800i64, 0..=MOST, Just(MOST)]
}

/// What a daemon has recorded, now and then with something that cannot be: two points that
/// have changed places, or all of them later than they were.
fn some_past() -> impl Strategy<Value = Vec<Point>> {
    let odd = prop_oneof![
        8 => Just((0usize, 0usize, 0i64)),
        1 => (0..60usize, 0..60usize, Just(0i64)),
        1 => (Just(0usize), Just(0usize), 0..5_000i64),
    ];
    (some_order(), odd).prop_map(|(mut points, (one, other, late))| {
        if one.max(other) < points.len() {
            points.swap(one, other);
        }
        for point in &mut points {
            point.at += late * MINUTE;
        }
        points
    })
}

fn some_order() -> impl Strategy<Value = Vec<Point>> {
    let flow = prop_oneof![
        30 => -90_000..90_000i64,
        1 => one(&[i64::MIN, -1_000_001, -1_000_000, 1_000_000, 1_000_001, i64::MAX]),
    ];
    let point = (
        1..90i64,
        0..104u32,
        some(flow),
        proptest::bool::weighted(0.85),
        prop_oneof![6 => 0..600i64, 1 => 0..15_000i64],
    );
    // One in four goes on for longer than the seven days, by its time in use.
    let slow = prop_oneof![3 => Just(1i64), 1 => Just(10i64)];
    let points = (proptest::collection::vec(point, 0..60), slow).prop_map(|(mut all, slow)| {
        all.iter_mut().for_each(|it| it.0 *= slow);
        all
    });
    let end = prop_oneof![4 => 0..3_000i64, 1 => 0..15_000i64];
    (points, end).prop_map(|(points, end)| {
        let mut at = START - end * MINUTE;
        let mut used = 9_000 * HOUR;
        let mut all: Vec<Point> = Vec::new();
        let mut follows = true;
        for (minutes, percent, flow, next, off) in points {
            all.push(Point {
                at,
                used,
                percent,
                flow,
                follows,
            });
            // Backwards: what follows is the later one.
            all.last_mut().unwrap().follows = next;
            used -= if next { minutes * MINUTE } else { 0 };
            at -= minutes * MINUTE + if next { 0 } else { off * MINUTE };
            follows = true;
        }
        all.reverse();
        all
    })
}

fn some_used() -> impl Strategy<Value = Used> {
    let energy = prop_oneof![30 => -5..9_000i64, 1 => any::<i64>(), 1 => Just(i64::MAX)];
    let apps = proptest::collection::vec(energy, 0..30);
    prop_oneof![
        6 => (prop_oneof![20 => 0..40_000i64, 1 => any::<i64>()], apps).prop_map(|(total, apps)| Used::Apps {
            total,
            sure: Sure::Medium,
            apps: apps.iter().map(|energy| App { name: text("Tidewater"), energy: *energy }).collect(),
        }),
        1 => Just(Used::Adding),
        1 => Just(Used::Failed),
    ]
}

fn some_wish() -> impl Strategy<Value = Wish> {
    let levels = (some_level(), some_level()).prop_map(|(low, critical)| Levels {
        low,
        critical,
        full: true,
    });
    let reserve = (any::<bool>(), 0..25u32, 0..400u32);
    let idle = (any::<bool>(), some_span(), some_span(), some_lid());
    let idle = idle.prop_map(|(same, battery, plugged, lid)| Idle {
        same,
        battery,
        plugged,
        lid,
    });
    let tune = one(&[Tune::Adaptive, Tune::Trickle, Tune::Screen, Tune::Graphics]);
    let plain = one(&[
        Wish::Protect,
        Wish::Once,
        Wish::Pause,
        Wish::Calibrate,
        Wish::Stop,
        Wish::Follow,
        Wish::Awake,
        Wish::Read,
        Wish::Again,
        Wish::Drop,
    ]);
    prop_oneof![
        8 => plain,
        2 => (0..101u32, 0..102u32).prop_map(|(a, b)| Wish::Limits(a, b)),
        2 => some_mode().prop_map(Wish::Mode),
        2 => some_rest().prop_map(Wish::Rest),
        1 => (tune, any::<bool>()).prop_map(|(tune, on)| Wish::Tune(tune, on)),
        1 => levels.prop_map(Wish::Levels),
        1 => reserve.prop_map(|(on, at, warn)| Wish::Reserve(Reserve { on, at, warn })),
        1 => idle.prop_map(Wish::Idle),
    ]
}

fn some_key() -> impl Strategy<Value = Key> {
    prop_oneof![
        6 => one(&[Key::Up, Key::Down, Key::Left, Key::Right, Key::Home, Key::End, Key::Back]),
        2 => (0..10u32).prop_map(Key::Digit),
    ]
}

fn event() -> impl Strategy<Value = Event> {
    let lines = [
        Line::Stop,
        Line::Resume,
        Line::Low,
        Line::Critical,
        Line::Hibernate,
    ];
    let hands = [Hand::Suspend, Hand::Hibernate];
    let pages = [Page::First, Page::Levels, Page::Used, Page::Health];
    let replies = [Reply::Done, Reply::Done, Reply::Refused, Reply::Unknown];
    prop_oneof![
        5 => some_told().prop_map(|told| Event::News(News::Told(told))),
        6 => (0..4u32).prop_map(Event::Does),
        1 => Just(Event::News(News::Down)),
        4 => (0..4u32, one(&replies)).prop_map(|(n, reply)| Event::Answer(n, reply)),
        3 => any::<bool>().prop_map(Event::At),
        6 => some_used().prop_map(Event::Serves),
        3 => (0..4u32, some_past()).prop_map(|(n, points)| Event::Past(n, points)),
        2 => (0..4u32, some_used()).prop_map(|(n, used)| Event::Used(n, used)),
        10 => some_wish().prop_map(Event::Wish),
        10 => (some_key(), any::<bool>()).prop_map(|(key, big)| Event::Key(key, big)),
        2 => one(&lines).prop_map(Event::Line),
        2 => (any::<bool>(), one(&hands)).prop_map(|(plugged, hand)| Event::Handle(plugged, hand)),
        2 => Just(Event::Moment),
        1 => Just(Event::App),
        2 => (0..900u32).prop_map(Event::Drag),
        1 => (0..12_000u32).prop_map(Event::Drag),
        1 => (0..80usize).prop_map(Event::Point),
        1 => Just(Event::PutBack),
        1 => Just(Event::LetGo),
        3 => Just(Event::Save),
        // Half of them on the row that has all the tabs.
        3 => (prop_oneof![Just(0usize), 0..7usize], one(&pages)).prop_map(|(row, page)| Event::Turn(row, page)),
        1 => one(&[0u32, 7]).prop_map(Event::Pack),
        1 => one(&[Range::Hours, Range::Day, Range::Week]).prop_map(Event::Range),
        1 => one(&[Period::Charge, Period::Week]).prop_map(Event::Since),
        1 => proptest::bool::weighted(0.8).prop_map(Event::Open),
        2 => Just(Event::Wait),
        1 => (-3_000..3_000i64).prop_map(Event::Set),
    ]
}

/// Things that seldom come one after the other by themselves, close to each other.
fn some_story() -> impl Strategy<Value = Vec<Event>> {
    let down = || Event::News(News::Down);
    let maybe = |event: Event| any::<bool>().prop_map(move |is| is.then(|| event.clone()));
    // A way of sleeping is asked for, begun, answered and over, in this order or without
    // one of them, and the daemon is away in between.
    let rest = (
        some_rest(),
        maybe(Event::At(true)),
        maybe(Event::Answer(0, Reply::Done)),
        maybe(down()),
        maybe(Event::At(true)),
    );
    let rest = rest.prop_map(|(rest, begins, answer, down, still)| {
        let all = [
            Some(Event::Wish(Wish::Rest(rest))),
            begins,
            answer,
            down,
            still,
        ];
        let all = all.into_iter().flatten();
        all.chain([Event::At(false)]).collect()
    });
    // A number is typed for one line, and then another line, or the same, is moved.
    let lines = [Line::Stop, Line::Resume, Line::Low, Line::Critical];
    let digits = proptest::collection::vec((0..10u32).prop_map(Key::Digit), 1..4);
    let moves = proptest::collection::vec(one(&[Key::Up, Key::Up, Key::Down]), 1..4);
    let typed =
        (one(&lines), digits, any::<bool>(), moves).prop_map(|(line, digits, other, moves)| {
            let other = other.then_some(Key::Left);
            let keys = digits.into_iter().chain(other).chain(moves);
            let keys = keys.map(|key| Event::Key(key, true));
            [Event::Line(line)].into_iter().chain(keys).collect()
        });
    // A limit of the second pack is in the hand, and other packs are told.
    let packs = some_told().prop_map(|told| {
        let hold = [
            Event::Pack(7),
            Event::Line(Line::Stop),
            Event::Key(Key::Up, false),
        ];
        let told = Event::News(News::Told(told));
        hold.into_iter().chain([told]).collect()
    });
    prop_oneof![rest, typed, packs]
}

fn events() -> impl Strategy<Value = Vec<(u64, Event)>> {
    let wait = prop_oneof![3 => 0..900u64, 2 => 900..70_000u64, 1 => Just(400_000u64)];
    let one = (wait, event()).prop_map(|it| vec![it]);
    let story = (0..300u64, some_story())
        .prop_map(|(wait, all)| all.into_iter().map(|it| (wait, it)).collect());
    let parts = prop_oneof![14 => one, 1 => story];
    proptest::collection::vec(parts, 1..60).prop_map(|all| all.concat())
}

/// Everything that was told last, as a daemon would tell it again.
fn as_told(m: &Model) -> Told {
    let mut battery = m.battery.clone();
    if let Some(battery) = &mut battery {
        battery.read = m.now.utc;
    }
    Told {
        battery,
        modes: m.modes.clone(),
        sleep: m.sleep.clone().unwrap_or_else(sleep),
        idle: m.idle,
        dozes: m.acts,
    }
}

fn run(m: &mut Model, now: Now, event: &Event) -> Turn {
    let back = |m: &Model, back: u32| m.last.wrapping_sub(back);
    match event {
        Event::News(news) => return m.hear(now, news.clone()),
        Event::Does(n) => {
            let ask = back(m, *n);
            let mut told = as_told(m);
            if let Some(errand) = m.errands.iter().find(|e| e.ask.number == ask) {
                done(&mut told, &errand.ask.want);
            }
            return m.hear(now, News::Told(told));
        }
        Event::At(begins) => {
            let mut told = as_told(m);
            let rest = m.errand(Kind::Rest).map(|it| it.ask.want);
            told.sleep.doing = match rest {
                Some(Want::Rest(rest)) if *begins => Some(rest),
                _ => None,
            };
            return m.hear(now, News::Told(told));
        }
        Event::Answer(n, reply) => return m.hear(now, answer(back(m, *n), *reply)),
        Event::Serves(used) => {
            let Some(errand) = m.errands.first() else {
                return m.pass(now);
            };
            let ask = errand.ask.number;
            let news = match errand.ask.want {
                Want::Past => News::Past {
                    ask,
                    points: vec![point(90, 70, -9_000), point(10, 69, -9_000)],
                },
                Want::Used(_) => News::Used {
                    ask,
                    used: used.clone(),
                },
                _ => answer(ask, Reply::Done),
            };
            return m.hear(now, news);
        }
        Event::Past(n, points) => {
            let ask = m.errand(Kind::Past).map_or(back(m, *n), |e| e.ask.number);
            let points = points.clone();
            return m.hear(now, News::Past { ask, points });
        }
        Event::Used(n, used) => {
            let ask = m.errand(Kind::Used).map_or(back(m, *n), |e| e.ask.number);
            let used = used.clone();
            return m.hear(now, News::Used { ask, used });
        }
        Event::Wish(wish) => return m.wish(now, *wish),
        Event::Open(true) => return m.open(now),
        Event::Turn(row, page) => {
            // Of all rows and tabs, also those that are not there.
            let rows = [
                Row::Battery,
                Row::Mode(Mode::Saver),
                Row::Mode(Mode::Balanced),
                Row::Mode(Mode::Performance),
                Row::Rest(Rest::Lock),
                Row::Rest(Rest::Suspend),
                Row::Rest(Rest::Hibernate),
            ];
            return m.turn_to(now, rows[*row], *page);
        }
        Event::Save => {
            let mut turn = m.pass(now);
            if let Some(want) = m.draft_want() {
                let wish = match want {
                    Want::Limits(_, resume, stop) => Wish::Limits(resume, stop),
                    Want::Levels(levels) => Wish::Levels(levels),
                    Want::Reserve(reserve) => Wish::Reserve(reserve),
                    Want::Idle(idle) => Wish::Idle(idle),
                    other => panic!("a draft asks for {other:?}"),
                };
                let saved = m.wish(now, wish);
                turn.asks.extend(saved.asks);
                turn.says = saved.says;
                m.let_go();
            }
            return turn;
        }
        _ => {}
    }
    let mut turn = m.pass(now);
    match event {
        Event::Key(key, big) => {
            m.key(*key, *big);
        }
        Event::Line(line) => m.hold_line(*line),
        Event::Handle(plugged, hand) => m.hold_idle(*plugged, *hand),
        Event::Moment => m.hold_moment(),
        Event::App => m.hold_app(),
        Event::Drag(to) => {
            m.drag_line(*to);
            m.drag_idle(*to);
        }
        Event::Point(place) => {
            m.point_at_moment(*place);
            m.point_at_app(*place);
        }
        Event::PutBack => m.put_back(),
        Event::LetGo => m.let_go(),
        Event::Pack(id) => m.show_pack(PackId(*id)),
        Event::Range(range) => m.look_back(*range),
        Event::Since(period) => {
            // This gives no turn itself.
            m.since(*period);
            let next = m.pass(now);
            turn.asks.extend(next.asks);
        }
        Event::Open(_) => m.shut(),
        _ => {}
    }
    turn
}

/// The way ahead, and what is past.
fn times_are_true(m: &Model) -> Result<(), TestCaseError> {
    let ahead = m.ahead();
    if let Some(battery) = &m.battery {
        // battery.end.old
        if m.is_old() {
            prop_assert!(ahead.is_empty() && m.left().is_none());
        }
        // battery.end.levels
        for pair in ahead.windows(2) {
            prop_assert!(pair[0].at <= pair[1].at, "out of order: {ahead:?}");
            let down = pair[0].percent >= pair[1].percent;
            prop_assert!(down, "not on the way: {ahead:?}");
        }
        for (i, one) in ahead.iter().enumerate() {
            prop_assert!(one.at > m.now.utc);
            prop_assert_eq!(one.mile == Mile::End, i + 1 == ahead.len());
            // battery.end.plugged, battery.levels.off
            if one.mile != Mile::End {
                prop_assert!(!battery.plugged && one.percent < battery.percent);
                let levels = m.levels().unwrap();
                let on = match one.mile {
                    Mile::Low => levels.low.on,
                    Mile::Critical => levels.critical.on,
                    _ => m.reserve().unwrap().on,
                };
                prop_assert!(on, "a level that is off is passed");
            }
        }
        // battery.end.way
        let bends = m.bends();
        let end = m.end();
        prop_assert!(bends.len() < 100 && (bends.is_empty() || end.is_some()));
        if let Some((target, at)) = end {
            let first = (m.now.utc, battery.percent);
            let all = [&[first], &bends[..], &[(at, target)]].concat();
            let ends = all.len() - 1;
            for (i, pair) in all.windows(2).enumerate() {
                prop_assert!(pair[0].0 < pair[1].0 || i + 1 == ends, "back in time");
                let falls = pair[0].1 > pair[1].1;
                let same = pair[0].1 == pair[1].1;
                prop_assert!(same && bends.is_empty() || falls == (battery.percent > target));
            }
            for (at, percent) in bends {
                prop_assert_eq!(m.reaches(percent), Some(at));
            }
        }
        // battery.known.absurd
        prop_assert!(m.reserve().is_none_or(|it| reserve_wrong(&it).is_none()));
        let can_be = |it: &Span| span(pair(it)).is_some();
        let times = m.times();
        prop_assert!(times.is_none_or(|it| can_be(&it.battery) && can_be(&it.plugged)));
        prop_assert!(battery.percent <= 100);
        prop_assert!(battery.flow.is_none_or(|flow| flow.abs() <= 1_000_000));
        for pack in &battery.packs {
            prop_assert!(health(pack).is_none_or(|health| health >= 0));
            prop_assert!(
                pack.limits
                    .is_none_or(|l| l.resume < l.stop && l.stop <= 100)
            );
        }
    }
    // battery.past.window, battery.past.off
    let spots = m.spots();
    spots_are_all(m, &spots)?;
    let width = m.width();
    prop_assert!((HOUR..=span_of(m.range)).contains(&width));
    prop_assert!(
        spots
            .iter()
            .all(|spot| (0..=span_of(m.range)).contains(&ago_of(spot)))
    );
    prop_assert!(
        spots
            .windows(2)
            .all(|pair| ago_of(&pair[0]) >= ago_of(&pair[1]))
    );
    for (i, spot) in spots.iter().enumerate() {
        if let Spot::Off { ago, from, to, .. } = spot {
            prop_assert!(from < to && i > 0);
            prop_assert_eq!(*ago, ago_of(&spots[i + 1]));
        }
    }
    prop_assert!(
        m.line()
            .iter()
            .all(|(ago, percent)| *ago <= span_of(m.range) && (0..=10_000).contains(percent))
    );
    // battery.past.mean
    let flows: Vec<i64> = spots
        .iter()
        .map(|spot| match spot {
            Spot::Point { flow, .. } => flow.unwrap_or(0),
            _ => 0,
        })
        .collect();
    // battery.past.measure
    let measure = m.measure();
    let told = m.battery.as_ref().and_then(|it| it.strongest);
    prop_assert!(measure % 10_000 == 0 && measure >= told.unwrap_or(60_000));
    prop_assert!(flows.iter().all(|flow| flow.abs() <= measure));
    let (most, least) = (flows.iter().max().copied(), flows.iter().min().copied());
    for bar in m.bars() {
        prop_assert!(bar.flow != 0 && bar.from > bar.to && bar.to >= 0 && bar.from <= width);
        prop_assert!(bar.flow <= most.unwrap_or(0).max(0) && bar.flow >= least.unwrap_or(0).min(0));
    }
    for spot in &spots {
        if let Spot::Point {
            ago,
            flow: Some(flow),
            ..
        } = spot
        {
            let there = m
                .bars()
                .iter()
                .any(|bar| bar.from >= *ago && *ago >= bar.to && (bar.flow > 0) == (*flow > 0));
            // Among many others it can be less than one milliwatt.
            prop_assert!(there || flow.abs() < 1_000, "{spot:?} is in no bar");
        }
    }
    for tick in m.ticks() {
        prop_assert!((0..=span_of(m.range)).contains(&tick.ago));
        prop_assert_eq!(
            (tick.at + i64::from(m.now.offset) * MINUTE).rem_euclid(HOUR),
            0
        );
    }
    Ok(())
}

/// `battery.past.window`: of what is known, all that is inside is there, and nothing else.
fn spots_are_all(m: &Model, spots: &[Spot]) -> Result<(), TestCaseError> {
    let (Some(battery), Some(past)) = (&m.battery, &m.past) else {
        prop_assert!(spots.is_empty());
        return Ok(());
    };
    let present = if m.is_old() { battery.read } else { m.now.utc };
    let Some(last) = past.iter().rfind(|it| it.at <= present) else {
        prop_assert!(spots.is_empty());
        return Ok(());
    };
    // The time in use goes on after the last point, but not for ever.
    let on = |from: i64, to: i64| (to - from).clamp(0, GAP);
    let used = last.used + on(last.at, present) + on(present, m.now.utc);
    let inside = |it: &&Point| it.at < present && used - it.used <= span_of(m.range);
    let wanted: Vec<i64> = past.iter().filter(inside).map(|it| it.at).collect();
    let shown = spots.iter().filter_map(|spot| match spot {
        Spot::Point { at, .. } => Some(*at),
        _ => None,
    });
    let shown: Vec<i64> = shown.collect();
    prop_assert_eq!(shown.split_last(), Some((&present, &wanted[..])));
    Ok(())
}

/// What must be true when these points were told: `battery.past.window`.
fn past_is_true(m: &Model, told: &[Point]) -> Result<(), TestCaseError> {
    let past = m.past.as_ref().unwrap();
    for two in past.windows(2) {
        prop_assert!(two[0].at < two[1].at && two[0].used <= two[1].used);
    }
    prop_assert!(past.iter().all(|it| it.at <= m.now.utc));
    let fits = |two: &[Point]| two[0].at < two[1].at && two[0].used <= two[1].used;
    if told.windows(2).all(fits) {
        // None is lost, but for those that no window can show: the last one of them is kept.
        let all: Vec<&Point> = told.iter().filter(|it| it.at <= m.now.utc).collect();
        let last = all.last().map_or(0, |it| it.used);
        let begins = last - span_of(Range::Week);
        let shown = all.iter().filter(|it| it.used >= begins).count();
        prop_assert_eq!(past.len(), (shown + 1).min(all.len()));
    }
    for point in past {
        // battery.known.none, battery.known.absurd
        let told = told.iter().find(|it| it.at == point.at).unwrap();
        prop_assert_eq!(point.flow, told.flow.filter(can_flow));
    }
    Ok(())
}

fn can_flow(flow: &i64) -> bool {
    (-1_000_000..=1_000_000).contains(flow)
}

/// What must be true when this was told: `battery.known.none`, `battery.known.absurd`.
/// What was told is there, and what was not told, or cannot be, is `None` and not a zero.
fn nothing_is_made_up(m: &Model, told: &Told) -> Result<(), TestCaseError> {
    let busy = |kind| m.is_busy(kind);
    prop_assert_eq!(m.battery.is_some(), told.battery.is_some());
    prop_assert_eq!(&m.modes, &told.modes);
    prop_assert_eq!(m.mode_on().is_some(), told.modes.is_some());
    let reserve = told.sleep.reserve.filter(|it| reserve_wrong(it).is_none());
    prop_assert!(busy(Kind::Reserve) && reserve.is_some() || m.reserve() == reserve);
    if reserve.is_none() {
        let cannot = told.sleep.hibernate == Can::No;
        prop_assert_eq!(
            m.reserve_guard(),
            if cannot {
                Guard::Cannot
            } else {
                Guard::NotKnown
            }
        );
        prop_assert!(m.ahead().iter().all(|it| it.mile != Mile::Hibernate));
    }
    prop_assert!(told.idle.is_some() || m.times().is_none());
    let (Some(is), Some(was)) = (&m.battery, &told.battery) else {
        prop_assert!(m.end().is_none() && m.left().is_none() && m.levels().is_none());
        prop_assert!(m.limits().is_none() && m.spots().is_empty() && m.bars().is_empty());
        return Ok(());
    };
    prop_assert_eq!(is.flow, was.flow.filter(can_flow));
    prop_assert!(is.read <= m.now.utc);
    if !matches!(was.outlook, Outlook::Ends { .. }) {
        prop_assert!(m.end().is_none() && m.left().is_none() && m.ahead().is_empty());
    }
    prop_assert_eq!(is.packs.len(), was.packs.len().min(PACKS));
    prop_assert_eq!(is.packs.len() + m.unshown, was.packs.len());
    for (is, was) in is.packs.iter().zip(&was.packs) {
        prop_assert_eq!(is.energy, was.energy.filter(|it| *it >= 0));
        prop_assert_eq!(is.full, was.full.filter(|it| *it > 0));
        prop_assert_eq!(is.new, was.new.filter(|it| *it > 0));
        prop_assert_eq!(is.cycles, was.cycles);
        prop_assert_eq!(health(is).is_some(), is.full.is_some() && is.new.is_some());
        let fits = |it: &Limits| it.resume < it.stop && it.stop <= 100;
        prop_assert_eq!(is.limits.is_some(), was.limits.as_ref().is_some_and(fits));
    }
    Ok(())
}

/// What must be true at any moment.
fn is_consistent(m: &Model) -> Result<(), TestCaseError> {
    times_are_true(m)?;
    // battery.ask.one
    for (i, a) in m.errands.iter().enumerate() {
        let others = &m.errands[i + 1..];
        prop_assert!(
            others
                .iter()
                .all(|b| kind(&a.ask.want) != kind(&b.ask.want))
        );
        // battery.ask.truth: it was answered, so only that keeps it here.
        if let (Want::Rest(rest), true, None) = (a.ask.want, a.said, m.gone) {
            prop_assert_eq!(m.resting(), Some(rest));
        }
        // battery.ask.end
        match a.until {
            Some(until) => {
                prop_assert!(until > m.now.ms && until <= m.now.ms + WORK_MS.max(ANSWER_MS));
                prop_assert!(!a.said || until <= m.now.ms + SHOW_MS);
            }
            None => {
                prop_assert!(matches!(a.ask.want, Want::Rest(rest) if m.resting() == Some(rest)))
            }
        }
    }
    // battery.ask.truth: what a message shows is not under way any more.
    if let Some(Failure::Asked(trouble)) = m.failure() {
        prop_assert!(!m.is_busy(kind(&trouble.want)));
    }
    // battery.limits.holds
    if let (Some(told), Some(shown)) = (m.this().and_then(|it| it.limits), m.limits()) {
        let shows_told = shown.resume == told.resume && shown.stop == told.stop;
        let keeps = told.holds.unwrap_or((told.resume, told.stop));
        prop_assert_eq!(
            m.keeps(),
            Some(if told.on {
                keeps
            } else {
                (shown.resume, shown.stop)
            })
        );
        prop_assert!(shows_told || !told.on || shown.holds.is_some());
    }
    // battery.levels.off
    let levels = m.levels();
    match m.level() {
        Zone::Low => prop_assert!(levels.unwrap().low.on),
        Zone::Critical => prop_assert!(levels.unwrap().critical.on),
        Zone::Normal => {}
    }
    // The chosen row and the pack exist.
    prop_assert!(m.rows().contains(&m.row) && m.has_page(m.page));
    let packs = m.battery.as_ref().map_or(0, |it| it.packs.len());
    prop_assert_eq!(m.this().is_some(), packs > 0);
    // battery.count.daemon
    prop_assert!(!m.is_down() || m.errands.iter().all(|e| e.ask.want == Want::Read));
    prop_assert_eq!(m.is_down(), m.bottom() == Bottom::Down);
    // battery.down.moment
    if let Some(gone) = m.gone {
        prop_assert!(!m.is_down() && gone > m.now.ms && gone <= m.now.ms + GONE_MS);
    }
    // battery.past.walk
    if let Some(Draft::Moment(place)) = m.draft {
        prop_assert!(place < m.places().max(1));
    }
    if let (Some(Draft::App(place)), Sums::Known(sum)) = (m.draft, m.sums()) {
        prop_assert!(place < sum.lines.len());
    }
    // battery.known.none: a history that is not there is on its way, or asked for again.
    let lacks = m.battery.is_some() && m.past.is_none() && !m.is_down() && m.gone.is_none();
    prop_assert!(!lacks || m.is_busy(Kind::Past) || m.past_failed.is_some());
    // battery.ask.offered: what cannot be set is not in the hand.
    if let Some(Draft::Level(draft)) = m.draft
        && draft.line == Line::Hibernate
    {
        prop_assert!(m.reserve().is_some() && !m.cannot_hibernate());
    }
    is_quiet(m)
}

/// `battery.clock.quiet`: nothing is due at the time of the call, and nothing before the
/// time that is named.
fn is_quiet(m: &Model) -> Result<(), TestCaseError> {
    let mut again = m.clone();
    let turn = again.pass(m.now);
    prop_assert!(turn.says.is_none() && turn.asks.is_empty(), "due: {turn:?}");
    prop_assert!(again == *m, "something was still to be done");
    let Some(due) = m.due() else {
        return Ok(());
    };
    let wait = due - 1 - m.now.ms;
    let turn = again.pass(Now {
        ms: due - 1,
        utc: m.now.utc + wait as i64,
        ..m.now
    });
    prop_assert!(
        turn.says.is_none() && turn.asks.is_empty(),
        "early: {turn:?}"
    );
    prop_assert!(again.errands == m.errands);
    // The oldest point may leave the window meanwhile, which is seen with the next minute.
    let same =
        |a: &Draft, b: &Draft| a == b || matches!((a, b), (Draft::Moment(_), Draft::Moment(_)));
    let drafts = (&again.draft, &m.draft);
    prop_assert!(drafts.0 == drafts.1 || matches!(drafts, (Some(a), Some(b)) if same(a, b)));
    prop_assert!(again.counts() == m.counts() && again.gone == m.gone);
    Ok(())
}

/// What a step or a pull leads to can be, but for how the two limits stand to each other.
fn is_in_reach(m: &Model) -> Result<(), TestCaseError> {
    if let Some(Draft::Limits(draft)) = m.draft {
        if draft.stops {
            prop_assert!(draft.stop.is_some_and(|it| it <= 100), "{draft:?}");
        } else {
            prop_assert!(draft.resume.is_some_and(|it| it < 100), "{draft:?}");
        }
    }
    Ok(())
}

/// What may be asked for.
fn may_be_asked(m: &Model, want: &Want) -> Result<(), TestCaseError> {
    match want {
        // battery.limits.valid, battery.limits.pack
        Want::Limits(id, resume, stop) => {
            prop_assert!(resume < stop && *stop <= 100);
            prop_assert!(m.pack_of(*id).unwrap().limits.is_some());
        }
        Want::Protect(id, _) | Want::Once(id) => {
            prop_assert!(m.pack_of(*id).unwrap().limits.is_some());
        }
        // battery.levels.valid
        Want::Levels(levels) => {
            prop_assert!(levels_wrong(levels).is_none());
            // battery.ask.offered
            let told = m.battery.as_ref().unwrap().levels;
            let same = [(levels.low, told.low), (levels.critical, told.critical)]
                .iter()
                .all(|(it, told)| it.does == Does::Keep || it.does == told.does);
            prop_assert!(same || m.modes.is_some());
        }
        Want::Reserve(reserve) => prop_assert!(reserve_wrong(reserve).is_none()),
        // battery.idle.valid
        Want::Idle(idle) => {
            let told = m.idle.unwrap();
            // battery.ask.offered
            let lid = idle.lid;
            let suspends = matches!(lid, Lid::Suspend | Lid::Both);
            let hibernates = matches!(lid, Lid::Hibernate | Lid::Both);
            prop_assert!(
                lid == told.lid
                    || !(suspends && m.can(Rest::Suspend) == Can::No)
                        && !(hibernates && m.can(Rest::Hibernate) == Can::No)
            );
            for (span, told) in [(idle.battery, told.battery), (idle.plugged, told.plugged)] {
                prop_assert!(i64::from(span.suspend) <= MOST && i64::from(span.more) <= MOST);
                // What the daemon has may stay as it is.
                let long = total(pair(&span)) > MOST && !m.cannot_hibernate();
                prop_assert!(!long || span == told, "{span:?}");
            }
        }
        _ => {}
    }
    Ok(())
}

/// How many of each. `SHE3LIST_CASES=100000` tries more.
fn cases() -> u32 {
    let wanted = std::env::var("SHE3LIST_CASES").ok();
    wanted.and_then(|it| it.parse().ok()).unwrap_or(4_000)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(cases()))]

    #[test]
    fn whatever_happens_the_record_makes_sense(events in events(), young in any::<bool>()) {
        let mut m = Model::new(Range::Hours, Period::Week);
        // The count of milliseconds may just have begun, or not.
        let begun = if young { start().ms } else { 0 };
        m.open(Now { ms: start().ms - begun, ..start() });
        let (mut ms, mut set) = (0, 0);
        for (wait, event) in &events {
            ms += wait;
            if let Event::Set(by) = event {
                set += by * MINUTE;
            }
            let now = after(ms);
            let now = Now { ms: now.ms - begun, utc: now.utc + set, ..now };
            let mut before = m.clone();
            let answered = m.errand(Kind::Rest).is_some_and(|it| it.said);
            let turn = run(&mut m, now, event);
            is_consistent(&m).map_err(|e| {
                TestCaseError::fail(format!("after {event:?}: {e}"))
            })?;
            if let Event::News(News::Told(told)) = event {
                nothing_is_made_up(&m, told).map_err(|e| {
                    TestCaseError::fail(format!("after {event:?}: {e}"))
                })?;
            }
            if let Event::Past(_, points) = event {
                // It was still waited for.
                let mut then = before.clone();
                then.pass(now);
                if before.is_busy(Kind::Past) && before.errand(Kind::Past) == then.errand(Kind::Past) {
                    past_is_true(&m, points)?;
                }
            }
            let own = |want: &Want| matches!(want, Want::Past | Want::Used(_));
            for ask in &turn.asks {
                may_be_asked(&m, &ask.want)?;
                // battery.count.daemon, battery.draft.leaves, battery.ask.unknown
                prop_assert!(own(&ask.want) || matches!(event, Event::Wish(_) | Event::Save),
                    "{event:?} asks for {ask:?}");
                // battery.down.quiet
                prop_assert!(!m.is_down() || ask.want == Want::Read);
                prop_assert!(m.gone.is_none());
            }
            before.pass(now);
            // battery.count.still
            if let (Some(was), Some(is)) = (before.counts(), m.counts()) {
                prop_assert!(is <= was);
            }
            // battery.end.stands
            if let (Some(was), Some(is)) = (&before.battery, &m.battery)
                && was == is && !m.is_old() && !before.is_old() {
                prop_assert_eq!(before.end(), m.end());
            }
            if let Event::Wish(wish) = event {
                let asked: Vec<Want> = turn.asks.iter().map(|ask| ask.want)
                    .filter(|want| !own(want)).collect();
                // battery.ask.offered
                match before.why(*wish) {
                    Some(why) => {
                        prop_assert_eq!(turn.says, Some(Word::Why(why)));
                        prop_assert!(asked.is_empty());
                    }
                    // battery.ask.again
                    None => match (wish, before.failure()) {
                        (Wish::Drop, Some(Failure::Asked(_))) => {
                            prop_assert!(asked.is_empty() && m.trouble.is_none());
                        }
                        (Wish::Again, Some(Failure::Asked(trouble))) => {
                            prop_assert_eq!(asked, vec![trouble.want]);
                        }
                        _ => prop_assert_eq!(asked.len(), 1),
                    },
                }
            }
            // To read again is to read all of it.
            if turn.says == Some(Word::Read) && m.open && m.row == Row::Battery
                && m.page == Page::Used && m.battery.is_some() && !m.is_down() {
                prop_assert!(m.is_busy(Kind::Used));
            }
            // battery.ask.truth
            if let Some(Word::Done(want)) = turn.says {
                prop_assert!(matches!(event, Event::News(_) | Event::Does(_)
                    | Event::At(_) | Event::Answer(..) | Event::Serves(_)));
                prop_assert!(!m.is_busy(kind(&want)));
                // Of these no message tells what became of them.
                let answered = matches!(event, Event::Answer(_, Reply::Done) | Event::Serves(_))
                    || before.errand(Kind::Rest).is_some_and(|it| it.said);
                if let Want::Rest(rest) = want {
                    let doing = m.sleep.as_ref().and_then(|it| it.doing);
                    prop_assert!(answered && doing != Some(rest));
                }
            }
            if let Some(Word::Failed(Want::Rest(_), true)) = turn.says {
                prop_assert!(!answered, "it had answered");
            }
            if matches!(event, Event::Key(Key::Up | Key::Down, _) | Event::Drag(_)) {
                is_in_reach(&m)?;
            }
            // battery.limits.pack
            if let (Event::News(_), Some(Draft::Limits(_)), Some(Draft::Limits(_))) =
                (event, &before.draft, &m.draft) {
                prop_assert_eq!(before.pack, m.pack, "what is in the hand is for another one");
            }
            for ask in &turn.asks {
                if let Want::Protect(id, _) | Want::Limits(id, ..) | Want::Once(id)
                    | Want::Pause(id, _) | Want::Calibrate(id, true) = ask.want {
                    let again = matches!(event, Event::Wish(Wish::Again));
                    prop_assert!(again || id == m.pack, "{id:?}, and {:?} is shown", m.pack);
                }
            }
            // battery.draft.leaves
            if matches!(event, Event::PutBack) {
                prop_assert!(!m.is_changed());
            }
        }
    }

    /// `battery.idle.back`, `battery.idle.valid`
    #[test]
    fn a_handle_goes_out_and_back(
        suspend in some_time(),
        more in some_time(),
        way in proptest::collection::vec(prop_oneof![0..900i64, 0..12_000i64], 0..8),
        first in any::<bool>(),
    ) {
        let from = Pair { suspend, more };
        let hand = if first { Hand::Suspend } else { Hand::Hibernate };
        for to in way {
            let pair = moved(from, hand, to);
            let times = span(pair).unwrap();
            prop_assert!(total(pair) == 0 || total(pair) > i64::from(times.suspend));
            prop_assert!(total(pair) <= MOST || pair == from, "{pair:?}");
            if hand == Hand::Hibernate {
                prop_assert_eq!(pair.suspend, suspend);
            } else if suspend > 0 && more > 0 && pair.suspend > 0 {
                let whole = suspend + more;
                prop_assert!(total(pair) == whole.min(MOST) || pair == from, "the other one stands");
            }
        }
        let home = match hand {
            Hand::Suspend => suspend,
            Hand::Hibernate if suspend > 0 => total(from),
            Hand::Hibernate => more,
        };
        prop_assert_eq!(moved(from, hand, home), from);
    }

    /// `battery.used.sum`
    #[test]
    fn the_energy_adds_up(used in some_used()) {
        let Used::Apps { total, apps, .. } = &used else {
            return Ok(());
        };
        let sum = sum(*total, Sure::Low, apps);
        let of = |lines: &[battery_core::used::Line]| lines.iter().map(|l| l.energy).sum::<i64>();
        prop_assert_eq!(of(&sum.lines[..sum.rows]), sum.total);
        if sum.lines.len() > sum.rows {
            prop_assert_eq!(of(&sum.lines[sum.rows..]), sum.lines[sum.rows - 1].energy);
        }
        let told = Some(*total).filter(|it| *it <= 1_000_000_000).unwrap_or(0);
        prop_assert!(sum.total >= told && sum.rows <= 5);
    }

    /// `battery.count.cancel`
    #[test]
    fn a_countdown_can_always_be_cancelled(told in some_told(), seconds in 1..300u32) {
        let mut m = panel();
        let told = Told { sleep: Sleep { counts: Some(seconds), ..told.sleep }, ..told };
        m.hear(start(), News::Told(told));
        for (row, page) in everywhere(&m) {
            let mut m = m.clone();
            m.turn_to(start(), row, page);
            prop_assert_eq!(m.bottom(), Bottom::Counts(seconds));
            for wish in [Wish::Calibrate, Wish::Stop] {
                let turn = m.clone().wish(start(), wish);
                prop_assert!(turn.asks.iter().any(|ask| ask.want == Want::Spare));
            }
        }
    }
}

proptest! {
    // Each of these has thousands of points.
    #![proptest_config(ProptestConfig::with_cases(cases() / 40))]

    /// `battery.past.window`: what stands out in an hour stays, however many points there
    /// are, and nothing is made up.
    #[test]
    fn a_long_history_keeps_what_stands_out(
        points in proptest::collection::vec(
            (1..400i64, 0..101u32, -60_000..60_000i64, proptest::bool::weighted(0.98)),
            thin::POINTS + 1..2 * thin::POINTS,
        ),
    ) {
        let (mut at, mut used) = (START, 9_000 * HOUR);
        let mut all: Vec<Point> = Vec::new();
        for (seconds, percent, flow, follows) in points {
            at += seconds * 1_000;
            used += if follows { seconds * 1_000 } else { 0 };
            all.push(Point { at, used, percent, flow: Some(flow), follows });
        }
        let kept = thin::thinned(all.clone());
        prop_assert!(kept.len() <= thin::MOST);
        // Whether it was off before that one is asked below, as of all of them.
        prop_assert_eq!(kept.last().map(|it| it.at), all.last().map(|it| it.at));
        let begins = used - span_of(Range::Week);
        let first = all.iter().rposition(|it| it.used < begins).unwrap_or(0);
        let all = &all[first..];
        prop_assert_eq!(kept.first(), all.first());
        // Each is one that was told, and says whether it was off since the one before it.
        let mut rest = all.iter();
        for (place, point) in kept.iter().enumerate() {
            let mut off = false;
            let told = rest.by_ref().inspect(|it| off |= !it.follows).find(|it| it.at == point.at);
            let follows = if place == 0 { point.follows } else { !off };
            prop_assert_eq!(told.map(|it| Point { follows, ..*it }), Some(*point));
        }
        for hour in 0..=(used - begins) / HOUR {
            let of = |points: &[Point]| {
                let points = points.iter().filter(|it| (used - it.used) / HOUR == hour);
                let points: Vec<_> = points.copied().collect();
                let charge = points.iter().map(|it| it.percent);
                let flow = points.iter().filter_map(|it| it.flow);
                let (into, out) = (flow.clone().filter(|it| *it > 0).max(), flow.filter(|it| *it < 0).min());
                (charge.clone().min(), charge.max(), into, out)
            };
            prop_assert_eq!(of(all), of(&kept), "{} hours ago", hour);
        }
    }
}

/// `battery.ask.end`: a daemon that says nothing at all.
#[test]
fn nothing_is_under_way_for_ever() {
    let mut m = panel_of(plugged());
    for wish in [
        Wish::Protect,
        Wish::Awake,
        Wish::Read,
        Wish::Mode(Mode::Saver),
    ] {
        assert_eq!(m.wish(start(), wish).asks.len(), 1);
    }
    let mut calls = 0;
    while !m.errands.is_empty() {
        let ms = m.due().unwrap() - start().ms;
        m.pass(after(ms));
        calls += 1;
        assert!(calls < 20, "it wakes too often");
    }
    assert!(m.now.ms <= start().ms + WORK_MS);
    assert_eq!(m.row, Row::Battery);
}
