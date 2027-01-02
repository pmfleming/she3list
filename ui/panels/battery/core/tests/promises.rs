//! The promises of `../../SPECS.md`, section 4, one test for each.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod common;

use battery_core::charge::{Ahead, Doing, Guard, Mile, OLD, Zone};
use battery_core::clock::{HOUR, MINUTE};
use battery_core::draft::{Draft, Key};
use battery_core::idle::{Hand, Pair, Step, moved, stepped, total};
use battery_core::levels::{Line, Rule, Wrong, stop_within};
use battery_core::model::{
    ANSWER_MS, GONE_MS, Kind, Model, PACKS, PAST_MS, Page, Row, SHOW_MS, WORK_MS, kind,
};
use battery_core::past::{Range, Recorded, Spot};
use battery_core::seam::*;
use battery_core::show::{BatteryEnd, Bottom, ByCharge, ModeEnd, RestEnd, Why, Wish, Word, health};
use battery_core::text::{LONGEST, shorten};
use battery_core::thin::{MOST, POINTS};
use battery_core::used::{APPS, Sums, Who, percent_of, sum, sums_of};
use common::*;

fn typed(m: &mut Model, digits: &str) {
    for digit in digits.chars() {
        assert!(m.key(Key::Digit(digit.to_digit(10).unwrap()), false));
    }
}

fn past(m: &mut Model, points: Vec<Point>) {
    m.past = Some(points);
}

// ---- What is known ----

/// `battery.known.none`
#[test]
fn what_was_not_told_is_not_a_zero() {
    let mut bare = told_with(|b| {
        b.flow = None;
        b.outlook = Outlook::Estimating;
        let pack = &mut b.packs[0];
        (pack.energy, pack.full, pack.new, pack.cycles) = (None, None, None, None);
        pack.limits = None;
    });
    bare.modes = None;
    bare.idle = None;
    let m = panel_of(bare);
    assert_eq!(m.battery_end(), BatteryEnd::Estimating);
    assert_eq!(m.left(), None);
    assert!(m.ahead().is_empty());
    assert_eq!(health(m.this().unwrap()), None);
    assert_eq!((m.limits(), m.times()), (None, None));
    assert_eq!(m.mode_end(Mode::Saver), ModeEnd::NotAvailable);
    // The levels are still known, but not which mode was picked.
    let bands: Vec<_> = m.bands().iter().map(|it| (it.mode, it.waits)).collect();
    assert_eq!(bands[0], (None, false));
    assert!(bands[1..].iter().all(|it| it.1), "{bands:?}");
    let Some(Spot::Point { flow, .. }) = m.spot(m.present_place()) else {
        panic!("now is a point");
    };
    assert_eq!(flow, None);
    let new = Model::new(Range::Hours, Period::Week);
    assert_eq!(new.bottom(), Bottom::New);
    assert_eq!(new.battery_end(), BatteryEnd::Empty);
}

/// `battery.known.absurd`
#[test]
fn what_cannot_be_is_not_believed() {
    let m = panel_of(told_with(|b| {
        b.percent = 130;
        b.flow = Some(-2_000_000);
        b.outlook = Outlook::Ends {
            target: 0,
            seconds: 4_000_000,
        };
        b.packs[0].full = Some(0);
        b.packs[0].limits.as_mut().unwrap().resume = 90;
        b.read = START + HOUR;
    }));
    let battery = m.battery.as_ref().unwrap();
    assert_eq!((battery.percent, battery.flow), (100, None));
    assert_eq!(battery.outlook, Outlook::Nothing);
    assert_eq!(
        (battery.packs[0].full, battery.packs[0].limits),
        (None, None)
    );
    assert_eq!(battery.read, START, "nothing was read after now");
    let mut m = panel();
    let ask = m.wish(start(), Wish::Read);
    assert_eq!(want(&ask), Want::Read);
    let mut told = told();
    told.battery.as_mut().unwrap().newest = START + 1;
    let turn = m.hear(start(), News::Told(told));
    let points = vec![point(30, 80, 0), point(40, 70, 0), point(-10, 60, 0)];
    let ask = number(&turn);
    m.hear(start(), News::Past { ask, points });
    assert_eq!(
        m.past.as_ref().unwrap().len(),
        1,
        "in order, and not from later"
    );
}

// ---- The end ----

/// `battery.end.stands`
#[test]
fn the_end_is_a_moment() {
    let mut m = panel();
    let end = m.end().unwrap();
    assert_eq!(end, (0, START + 170 * MINUTE));
    assert_eq!(m.left(), Some(170 * MINUTE));
    m.pass(after(90_000));
    assert_eq!(m.end(), Some(end));
    assert_eq!(m.left(), Some(170 * MINUTE - 90_000));
}

/// `battery.end.levels`
#[test]
fn the_levels_are_passed_on_the_way() {
    let m = panel();
    let at = |mile, percent: i64| Ahead {
        mile,
        percent: percent as u32,
        at: START + (68 - percent) * 170 * MINUTE / 68,
        vain: false,
    };
    assert_eq!(
        m.ahead(),
        [
            at(Mile::Low, 20),
            at(Mile::Critical, 10),
            at(Mile::Hibernate, 4),
            at(Mile::End, 0)
        ]
    );
    // One that something blocks is there, but in vain.
    let mut told = told();
    told.sleep.block = Some(Block {
        app: text("Paper Boat"),
        why: text("Copying"),
    });
    let m = panel_of(told);
    let vain: Vec<bool> = m.ahead().iter().map(|a| a.vain).collect();
    assert_eq!(vain, [false, false, true, false]);
    assert_eq!(m.reserve_guard(), Guard::Blocked);
}

fn steps(all: &[(u32, u32)]) -> Vec<Bend> {
    let step = |&(minutes, percent): &(u32, u32)| Bend {
        seconds: minutes * 60,
        percent,
    };
    all.iter().map(step).collect()
}

/// `battery.end.way`
#[test]
fn the_levels_lie_on_the_way_that_the_daemon_tells() {
    let way = |way: &[(u32, u32)]| panel_of(told_with(|b| b.way = steps(way)));
    let when = |m: &Model, percent| m.reaches(percent).map(|at| (at - START) / MINUTE);
    // It empties fast down to 20%, and then the mode saves.
    let mut m = way(&[(30, 44), (60, 20), (115, 10)]);
    let at = [44, 32, 20, 15, 10, 5, 0].map(|percent| when(&m, percent).unwrap());
    assert_eq!(at, [30, 45, 60, 87, 115, 142, 170]);
    let ahead: Vec<i64> = m.ahead().iter().map(|a| (a.at - START) / MINUTE).collect();
    assert_eq!(ahead, [60, 115, 148, 170]);
    let bends = |m: &Model| -> Vec<u32> { m.bends().iter().map(|it| it.1).collect() };
    assert_eq!(bends(&m), [44, 20, 10]);
    assert_eq!((when(&m, 68), when(&m, 69)), (None, None));
    // What is behind now is not ahead.
    let read = m.battery.as_mut().unwrap();
    read.way.insert(
        0,
        Bend {
            seconds: 60,
            percent: 67,
        },
    );
    m.pass(after(100_000));
    assert_eq!(bends(&m), [44, 20, 10]);
    m.pass(after(OLD as u64));
    assert!(m.bends().is_empty() && m.reaches(20).is_none());

    // It says the same several times, as whole per cents do: the first time counts.
    let m = way(&[(0, 68), (5, 68), (30, 44), (40, 44), (60, 20), (170, 0)]);
    assert_eq!((bends(&m), when(&m, 44)), (vec![44, 20], Some(30)));
    // Up to the limit, slower at the end.
    let m = panel_of(told_with(|b| {
        let ends = Outlook::Ends {
            target: 100,
            seconds: 90 * 60,
        };
        (b.plugged, b.flow, b.outlook) = (true, Some(30_000), ends);
        b.way = steps(&[(30, 88), (50, 96)]);
    }));
    assert_eq!((when(&m, 88), when(&m, 98)), (Some(30), Some(70)));
}

/// `battery.end.way`
#[test]
fn a_way_that_cannot_be_is_straight() {
    let straight = panel();
    for way in [
        &[(30, 44), (60, 50)][..],
        &[(30, 70)],
        &[(60, 44), (30, 20)],
        &[(30, 44), (30, 20)],
        &[(30, 44), (171, 10)],
        &[(170, 10)],
        &[(0, 60)],
        &[(30, 0), (40, 0), (50, 1)],
    ] {
        let m = panel_of(told_with(|b| b.way = steps(way)));
        assert!(m.bends().is_empty(), "{way:?}");
        assert_eq!(m.ahead(), straight.ahead(), "{way:?}");
    }
    // Nothing is foretold, and so there is no way either.
    let m = panel_of(told_with(|b| {
        (b.outlook, b.way) = (Outlook::Estimating, steps(&[(30, 44)]));
    }));
    assert!(m.bends().is_empty() && m.ahead().is_empty());
}

/// `battery.end.old`
#[test]
fn from_an_old_reading_nothing_follows() {
    let mut m = panel();
    m.pass(after(OLD as u64 - 1));
    assert!(m.end().is_some());
    m.pass(after(OLD as u64));
    assert_eq!((m.end(), m.left()), (None, None));
    assert!(m.ahead().is_empty());
    assert_eq!(m.battery_end(), BatteryEnd::Old(OLD));
    assert_eq!(m.bottom(), Bottom::Old(OLD));
}

/// `battery.end.plugged`
#[test]
fn a_weak_charger_does_not_pass_the_levels() {
    let m = panel_of(told_with(|b| b.plugged = true));
    assert_eq!(m.doing(), Doing::Draining);
    let miles: Vec<Mile> = m.ahead().iter().map(|a| a.mile).collect();
    assert_eq!(miles, [Mile::End]);
    let low = panel_of(told_with(|b| (b.plugged, b.percent) = (true, 5)));
    assert_eq!((low.zone(), low.level()), (Zone::Normal, Zone::Normal));
}

#[test]
fn it_says_what_the_battery_does() {
    let doing = |change: &dyn Fn(&mut Battery)| {
        let mut told = plugged();
        change(told.battery.as_mut().unwrap());
        panel_of(told).doing()
    };
    assert_eq!(doing(&|_| {}), Doing::Between);
    assert_eq!(doing(&|b| b.percent = 80), Doing::Stopped(80));
    assert_eq!(doing(&|b| b.percent = 60), Doing::Waiting);
    assert_eq!(doing(&|b| b.percent = 100), Doing::Full);
    assert_eq!(doing(&|b| b.flow = Some(20_000)), Doing::Charging);
    assert_eq!(doing(&|b| b.packs[0].paused = true), Doing::Paused);
    assert_eq!(doing(&|b| b.packs[0].once = true), Doing::Once);
    assert_eq!(doing(&|b| b.plugged = false), Doing::OnBattery);
    let calibrates = |b: &mut Battery| {
        b.packs[0].calibrates = Some(Phase::Draining);
        b.flow = Some(-9_000);
    };
    assert_eq!(doing(&calibrates), Doing::Calibrating);
    let mut none = told();
    none.battery = None;
    assert_eq!(panel_of(none).doing(), Doing::None);
}

// ---- The past ----

/// `battery.past.window`
#[test]
fn the_window_holds_what_is_inside_it() {
    let mut m = panel();
    let all: Vec<Point> = (1..40).rev().map(|i| point(i * 15, 50, -1_000)).collect();
    past(&mut m, all);
    assert_eq!(m.width(), 6 * HOUR);
    // 24 quarters of an hour, and now.
    assert_eq!(m.spots().len(), 25);
    assert_eq!(ago_of(&m.spots()[0]), 6 * HOUR);
    m.look_back(Range::Day);
    assert_eq!(m.spots().len(), 40);
    assert_eq!(m.width(), 39 * 15 * MINUTE, "as long as what there is");
    past(&mut m, vec![point(10, 50, 0)]);
    assert_eq!(m.width(), HOUR, "but at least an hour");
    past(&mut m, Vec::new());
    assert!(m.recorded() == Recorded::Nothing && m.bars().is_empty() && m.ticks().is_empty());
}

/// `battery.past.off`
#[test]
fn time_while_it_was_off_has_no_width() {
    let mut m = panel();
    let mut before = point(600, 80, -5_000);
    before.used = point(15, 0, 0).used;
    let mut on = point(15, 64, -5_000);
    on.follows = false;
    past(&mut m, vec![before, on]);
    let spots = m.spots();
    let ago = 15 * MINUTE;
    assert_eq!(ago_of(&spots[0]), ago);
    let off = Spot::Off {
        ago,
        from: before.at,
        to: on.at,
        was: 80,
        is: 64,
    };
    assert_eq!(spots[1], off);
    assert_eq!(m.line()[..2], [(ago, 8_000), (ago, 6_400)]);
    // Now is not far behind a daemon that has slept.
    let mut m = panel_of(told_with(|b| b.read = START - 5 * HOUR));
    past(&mut m, vec![point(300, 50, 0)]);
    assert_eq!(ago_of(m.spots().last().unwrap()), 20 * MINUTE);
}

/// `battery.past.walk`
#[test]
fn every_place_can_be_walked_to() {
    let mut m = panel();
    m.hold_moment();
    let now = m.present_place();
    assert_eq!(m.draft, Some(Draft::Moment(now)));
    let mut seen = vec![now];
    while m.key(Key::Right, false) {
        let Some(Draft::Moment(place)) = m.draft else {
            panic!("still walking")
        };
        if seen.contains(&place) {
            break;
        }
        seen.push(place);
    }
    assert_eq!(seen.len(), 5, "now, three levels and the end");
    assert!(matches!(m.spot(*seen.last().unwrap()), Some(Spot::Ahead(a)) if a.mile == Mile::End));
    m.key(Key::End, false);
    assert_eq!(m.draft, Some(Draft::Moment(now)));
    m.key(Key::Home, false);
    m.key(Key::Left, true);
    assert_eq!(m.draft, Some(Draft::Moment(0)));
    m.key(Key::Right, true);
    assert_eq!(m.draft, Some(Draft::Moment(4)));
}

/// `battery.past.mean`
#[test]
fn a_bar_is_what_flowed() {
    let mut m = panel();
    m.battery.as_mut().unwrap().flow = None;
    past(
        &mut m,
        vec![
            point(70, 50, 90_000),
            point(58, 50, 40_000),
            point(55, 50, 20_000),
            point(50, 50, -30_000),
            point(35, 50, 0),
            point(20, 50, 0),
        ],
    );
    let bars: Vec<i64> = m.bars().iter().map(|bar| bar.flow).collect();
    // The first one is of a stretch that is not whole. In the second one 40 W went in for
    // twelve minutes, and 20 W for five.
    let mean = (40_000 * 12 + 20_000 * 5) / 17;
    assert_eq!(bars, [90_000, mean, -30_000]);
}

/// `battery.past.mean`: in a day and a week the time in which nothing flowed counts too, but
/// not that of which nothing is known.
#[test]
fn a_long_bar_tells_how_much_flowed_in_all_its_time() {
    let mut m = panel();
    m.battery.as_mut().unwrap().flow = None;
    // 40 W for half an hour, and nothing for an hour and a half: 10 W in two hours.
    let steady = |minutes: i64, flow| steady(minutes, 50, flow);
    let into = (91..=120).rev().map(|at| steady(at, 40_000));
    let mut points: Vec<Point> = into.chain((1..=90).rev().map(|at| steady(at, 0))).collect();
    past(&mut m, points.clone());
    m.look_back(Range::Week);
    let bars: Vec<i64> = m.bars().iter().map(|bar| bar.flow).collect();
    assert_eq!(bars, [10_000]);
    // In a short one it is how strong it was while it flowed.
    m.look_back(Range::Hours);
    assert!(m.bars().iter().all(|bar| bar.flow == 40_000));
    for point in &mut points[30..] {
        point.flow = None;
    }
    past(&mut m, points);
    m.look_back(Range::Week);
    let bars: Vec<i64> = m.bars().iter().map(|bar| bar.flow).collect();
    assert_eq!(bars, [40_000]);
}

/// `battery.past.measure`
#[test]
fn a_bar_means_the_same_in_every_view() {
    let ranges = [Range::Hours, Range::Day, Range::Week];
    let measure = |strongest, points: Vec<Point>| {
        let mut m = panel_of(told_with(|it| it.strongest = strongest));
        past(&mut m, points);
        let all = ranges.map(|range| {
            m.look_back(range);
            m.measure()
        });
        assert!(all[0] == all[1] && all[1] == all[2], "{all:?}");
        all[0]
    };
    // The strongest one was two days ago.
    let points = || vec![point(48 * 60, 50, -43_100), point(50, 50, 20_000)];
    assert_eq!(measure(Some(43_100), points()), 50_000);
    assert_eq!(measure(Some(50_000), points()), 50_000);
    assert_eq!(measure(Some(96_500), points()), 100_000);
    assert_eq!(measure(Some(8_000), Vec::new()), 10_000);
    // Nobody has told it, or something that cannot be.
    for none in [None, Some(0), Some(-5), Some(2_000_000)] {
        assert_eq!(measure(none, points()), 60_000);
    }
    // No bar is cut off by a daemon that is wrong.
    assert_eq!(measure(None, vec![point(60, 50, -88_000)]), 90_000);
    assert_eq!(measure(Some(20_000), points()), 50_000);
}

#[test]
fn a_day_begins_at_midnight_on_the_wall() {
    let mut m = panel();
    m.look_back(Range::Day);
    let all: Vec<Point> = (1..80).rev().map(|i| point(i * 15, 50, -1_000)).collect();
    past(&mut m, all);
    let ticks = m.ticks();
    assert!(ticks[0].day);
    // 11:20 on the wall, so midnight was 11 h 20 min ago.
    assert_eq!(ticks[0].ago, 11 * HOUR + 20 * MINUTE);
    let hours: Vec<i64> = ticks[1..].iter().map(|t| t.ago / HOUR).collect();
    assert_eq!(hours, [17, 11, 5], "18:00, midnight and 6:00");
}

// ---- Limits ----

/// `battery.limits.valid`
#[test]
fn a_limit_is_only_asked_for_if_it_can_be() {
    let mut m = panel();
    m.hold_limits(true);
    typed(&mut m, "60");
    assert_eq!(m.rule(), Some(Rule::ResumeBelow));
    assert_eq!(m.draft_want(), None);
    m.key(Key::Back, false);
    m.key(Key::Back, false);
    assert_eq!(m.rule(), Some(Rule::NeedsNumber));
    typed(&mut m, "0");
    assert_eq!(m.rule(), Some(Rule::Stop));
    m.key(Key::Left, false);
    typed(&mut m, "55");
    m.key(Key::Right, false);
    typed(&mut m, "95");
    assert_eq!(m.draft_want(), Some(Want::Limits(PackId(0), 55, 95)));
    m.drag_line(20);
    assert_eq!(m.line_at(Line::Stop), Some(56), "not under the other one");
    let turn = m.wish(start(), Wish::Limits(90, 80));
    assert_eq!(turn.says, Some(Word::Why(Why::NoNumber(Wrong::Resume))));
    let why = m.why(Wish::Limits(90, 101));
    assert_eq!(why, Some(Why::NoNumber(Wrong::Stop)));
}

/// `battery.limits.holds`
#[test]
fn the_old_limits_hold_until_the_battery_has_taken_the_new() {
    let mut now = plugged();
    let mut m = panel_of(now.clone());
    let turn = m.wish(start(), Wish::Limits(50, 60));
    let limits = m.limits().unwrap();
    assert_eq!((limits.resume, limits.stop), (50, 60));
    assert_eq!((m.holds(), m.keeps()), (Some((70, 80)), Some((70, 80))));
    assert_eq!(m.goal(), 80);
    // Refused: what was asked is still shown, with what holds.
    let ask = number(&turn);
    m.hear(start(), answer(ask, Reply::Refused));
    assert_eq!(m.holds(), Some((70, 80)));
    assert_eq!(m.bottom(), Bottom::Refused(Want::Limits(PackId(0), 50, 60)));
    let again = m.wish(start(), Wish::Again);
    // It took the wish, and keeps to something else.
    let limits = &mut now.battery.as_mut().unwrap().packs[0].limits;
    let limits = limits.as_mut().unwrap();
    (limits.resume, limits.stop, limits.holds) = (50, 60, Some((45, 60)));
    m.hear(after(10), answer(number(&again), Reply::Done));
    let turn = m.hear(after(20), News::Told(now));
    assert_eq!(turn.says, None, "not done");
    let turn = m.pass(after(10 + SHOW_MS));
    assert_eq!(turn.says, Some(Word::Took(PackId(0), 45, 60)));
    assert_eq!(m.battery_end(), BatteryEnd::Holds(45, 60));
}

/// `battery.limits.pack`
#[test]
fn a_limit_is_for_the_pack_that_is_shown() {
    let mut m = panel_of(told_with(|b| b.packs.push(pack(7))));
    assert!(m.has_several());
    m.show_pack(PackId(7));
    m.hold_limits(true);
    m.key(Key::Up, true);
    assert_eq!(m.draft_want(), Some(Want::Limits(PackId(7), 70, 85)));
    let turn = m.wish(start(), Wish::Protect);
    assert_eq!(want(&turn), Want::Protect(PackId(7), true));
    m.show_pack(PackId(0));
    m.hear(start(), answer(number(&turn), Reply::Refused));
    let turn = m.wish(start(), Wish::Again);
    assert_eq!(want(&turn), Want::Protect(PackId(7), true), "the same one");
    // The pack is taken out.
    m.show_pack(PackId(7));
    m.hear(start(), News::Told(told()));
    assert_eq!(m.pack, PackId(0));
}

/// `battery.ask.end`: a request has one answer. A second one says nothing and keeps
/// nothing waiting, whatever was asked.
#[test]
fn only_the_first_answer_counts() {
    let all = [
        Wish::Awake,
        Wish::Mode(Mode::Saver),
        Wish::Tune(Tune::Trickle, true),
        Wish::Limits(60, 90),
        Wish::Rest(Rest::Suspend),
    ];
    for wish in all {
        let mut m = panel();
        let turn = m.wish(start(), wish);
        let ask = number(&turn);
        if wish == Wish::Rest(Rest::Suspend) {
            // This one is over with its answer, if the daemon is not at it any more.
            let mut told = told();
            told.sleep.doing = Some(Rest::Suspend);
            m.hear(after(5), News::Told(told));
        }
        m.hear(after(10), answer(ask, Reply::Done));
        for reply in [Reply::Unknown, Reply::Refused] {
            let turn = m.hear(after(20), answer(ask, reply));
            assert_eq!((turn.says, m.trouble), (None, None), "{wish:?}, {reply:?}");
        }
        if wish != Wish::Rest(Rest::Suspend) {
            let mut at = 1_000;
            while at <= 10_000 {
                m.hear(after(at), answer(ask, Reply::Done));
                at += 1_000;
            }
            assert!(!m.is_busy(kind(&want(&turn))), "{wish:?}");
        }
    }
}

/// `battery.limits.pack`: what is in the hand is for one pack and goes with it.
#[test]
fn a_limit_in_the_hand_is_not_for_another_pack() {
    let with = |ids: &[u32]| told_with(|b| b.packs = ids.iter().map(|id| pack(*id)).collect());
    // One is taken out; or of three another one is told second.
    for (was, is) in [(&[0, 1][..], &[0][..]), (&[0, 1, 2], &[0, 2, 1])] {
        let mut m = panel_of(with(was));
        m.show_pack(PackId(1));
        m.hold_limits(true);
        m.key(Key::Up, false);
        assert!(m.draft_want().is_some());
        m.hear(after(10), News::Told(with(is)));
        assert_eq!(
            (m.pack, m.draft_want(), m.draft),
            (PackId(0), None, None),
            "{is:?}"
        );
    }
    // It stays if only their order is another.
    let mut m = panel_of(with(&[0, 1]));
    m.show_pack(PackId(1));
    m.hold_limits(true);
    m.key(Key::Up, false);
    m.hear(after(10), News::Told(with(&[1, 0])));
    assert_eq!(m.draft_want(), Some(Want::Limits(PackId(1), 70, 81)));
}

// ---- Levels ----

/// `battery.levels.valid`
#[test]
fn the_levels_keep_their_order() {
    let mut m = panel();
    m.hold_line(Line::Low);
    typed(&mut m, "9");
    assert_eq!(m.rule(), Some(Rule::CriticalAt(10)));
    m.drag_line(3);
    assert_eq!(m.line_at(Line::Low), Some(10));
    m.hold_line(Line::Critical);
    m.key(Key::Up, true);
    m.key(Key::Up, true);
    m.key(Key::Up, true);
    assert_eq!(m.line_at(Line::Critical), Some(20));
    m.hold_line(Line::Hibernate);
    typed(&mut m, "21");
    assert_eq!(m.rule(), Some(Rule::Takes(1, 20)));
    m.key(Key::Down, true);
    assert_eq!(m.rule(), None);
    let reserve = Reserve {
        on: true,
        at: 0,
        warn: 60,
    };
    let wrong = |wrong| Some(Why::NoNumber(wrong));
    assert_eq!(m.why(Wish::Reserve(reserve)), wrong(Wrong::Reserve));
    let reserve = Reserve {
        at: 5,
        warn: 301,
        ..reserve
    };
    assert_eq!(m.why(Wish::Reserve(reserve)), wrong(Wrong::Warning));
    let mut over = levels();
    over.critical.at = 30;
    assert_eq!(m.why(Wish::Levels(over)), wrong(Wrong::Critical));
    over.low.at = 101;
    assert_eq!(m.why(Wish::Levels(over)), wrong(Wrong::Low));
}

/// `battery.levels.off`
#[test]
fn a_level_that_is_off_does_nothing() {
    let mut told = told_with(|b| {
        b.percent = 15;
        b.levels.low.on = false;
    });
    let m = panel_of(told.clone());
    assert_eq!((m.zone(), m.level()), (Zone::Low, Zone::Normal));
    assert!(m.ahead().iter().all(|a| a.mile != Mile::Low));
    assert_eq!(m.mode_wanted(), Some(Mode::Performance));
    assert_eq!(m.comes_at(Mode::Balanced), None);
    told.battery.as_mut().unwrap().levels.low.on = true;
    let m = panel_of(told);
    assert_eq!(m.level(), Zone::Low);
    assert_eq!(m.mode_wanted(), Some(Mode::Balanced));
}

/// `battery.page.same`: a number that nobody has moved follows the daemon, and one that was
/// moved stays. What comes back then is what holds now, and to ask for that is to ask for
/// nothing.
#[test]
fn what_is_in_the_hand_hears_the_news() {
    let news = || told_with(|b| b.levels.low.at = 25);
    let at = |m: &Model| m.line_at(Line::Low);
    let mut m = panel();
    m.hold_line(Line::Low);
    m.hear(after(10), News::Told(news()));
    assert_eq!(
        (at(&m), m.is_changed(), m.draft_want()),
        (Some(25), false, None)
    );
    m.key(Key::Up, false);
    assert_eq!(at(&m), Some(26));

    let mut m = panel();
    m.hold_line(Line::Low);
    m.key(Key::Up, false);
    let moved = at(&m);
    m.hear(after(10), News::Told(news()));
    assert_eq!((at(&m), m.is_changed()), (moved, true));
    typed(&mut m, "25");
    assert_eq!(m.draft_want(), None);
    m.key(Key::Down, false);
    m.put_back();
    assert_eq!(at(&m), Some(25));
}

// ---- Idle times ----

/// `battery.idle.valid`
#[test]
fn it_suspends_before_it_hibernates() {
    let mut m = panel();
    m.hold_idle(false, Hand::Hibernate);
    typed(&mut m, "20");
    assert_eq!(m.rule(), Some(Rule::Order));
    m.key(Key::Back, false);
    m.key(Key::Back, false);
    typed(&mut m, "99999");
    assert_eq!(m.rule(), Some(Rule::SevenDays));
    m.put_back();
    m.key(Key::Right, false);
    let Some(Want::Idle(idle)) = m.draft_want() else {
        panic!("times")
    };
    let span = Span {
        suspend: 30,
        more: 60,
    };
    assert_eq!((idle.battery, idle.plugged), (span, common::idle().plugged));
    // Typing the first one leaves the second where it stands.
    m.hold_idle(false, Hand::Suspend);
    typed(&mut m, "45");
    let Some(Draft::Idle(draft)) = m.draft else {
        panic!("times")
    };
    assert_eq!((draft.pair.suspend, total(draft.pair)), (45, 60));
}

/// `battery.idle.back`
#[test]
fn a_handle_that_comes_back_leaves_the_other_where_it_was() {
    let mut m = panel();
    m.hold_idle(false, Hand::Suspend);
    for minutes in [45, 90, 240, 0, 720, 5, 30] {
        m.drag_idle(minutes);
    }
    assert!(!m.is_changed());
    for key in [Key::Right, Key::Right, Key::End, Key::Home, Key::Left] {
        m.key(key, false);
        assert_eq!(m.rule(), None);
    }
    m.drag_idle(30);
    assert!(!m.is_changed());
    // Never by itself: the second time is kept for the lid.
    let pair = Pair {
        suspend: 30,
        more: 30,
    };
    let never = moved(pair, Hand::Suspend, 0);
    assert_eq!((never.suspend, never.more, total(never)), (0, 30, 0));
    assert_eq!(stepped(never, Hand::Suspend, Step::Shorter), Some(720));
}

#[test]
fn a_computer_that_cannot_hibernate_has_one_handle() {
    let mut told = told();
    told.sleep.hibernate = Can::No;
    let mut m = panel_of(told);
    m.hold_idle(false, Hand::Suspend);
    m.key(Key::Up, false);
    m.key(Key::Right, false);
    let Some(Want::Idle(idle)) = m.draft_want() else {
        panic!("times")
    };
    assert_eq!((idle.battery.suspend, idle.battery.more), (45, 30));
}

/// `battery.draft.leaves`
#[test]
fn nothing_is_asked_for_before_it_is_saved() {
    let mut m = panel();
    m.hold_line(Line::Low);
    m.drag_line(40);
    assert_eq!(m.line_at(Line::Low), Some(40));
    assert_eq!(m.levels().unwrap().low.at, 20, "what is in force waits");
    assert_eq!(m.ahead()[0].percent, 20);
    m.put_back();
    assert!(!m.is_changed() && m.draft_want().is_none());
    m.drag_line(40);
    m.let_go();
    assert_eq!(m.line_at(Line::Low), Some(20));
    assert!(m.errands.is_empty());
}

// ---- Energy ----

fn app(name: &str, energy: i64) -> App {
    App {
        name: text(name),
        energy,
    }
}

/// `battery.used.sum`
#[test]
fn the_rows_add_up() {
    let apps: Vec<App> = [5, 40, 0, 7, 30, 2, 11]
        .iter()
        .map(|e| app(&format!("App {e}"), *e))
        .collect();
    let sum = sum(100, Sure::High, &apps);
    assert_eq!(sum.rows, 5);
    let of = |lines: &[battery_core::used::Line]| lines.iter().map(|l| l.energy).sum::<i64>();
    assert_eq!(of(&sum.lines[..5]), 100);
    assert_eq!(sum.lines[4].who, Who::Others);
    assert_eq!(of(&sum.lines[5..]), sum.lines[4].energy);
    assert_eq!(sum.lines[0].who, Who::App(text("App 40")));
    assert_eq!(sum.lines[5].who, Who::Within(text("App 5")));
    assert_eq!(sum.lines[7].who, Who::Rest);
}

/// `battery.used.sum`, `battery.known.absurd`
#[test]
fn an_energy_that_cannot_be_is_not_told() {
    let of = |total, apps: &[i64]| {
        let apps = apps.iter().map(|energy| app("Lantern", *energy)).collect();
        let sure = Sure::High;
        sums_of(&Used::Apps { total, sure, apps })
    };
    let known = |sums: Sums| match sums {
        Sums::Known(sum) => {
            let rows: i64 = sum.lines[..sum.rows].iter().map(|it| it.energy).sum();
            (sum.total, rows)
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(
        known(of(9_000, &[i64::MAX, i64::MAX, 5_000])),
        (9_000, 9_000)
    );
    // With no total that can be, it is what the applications used.
    assert_eq!(known(of(i64::MAX, &[5_000, 300])), (5_300, 5_300));
    assert_eq!(of(i64::MAX, &[i64::MAX]), Sums::Failed);
    assert_eq!(of(-1, &[]), Sums::Failed);
    assert_eq!(of(0, &[]), Sums::Nothing);
}

/// `battery.used.sum`, and what is not named is counted.
#[test]
fn of_many_applications_the_largest_are_named() {
    let mut m = panel();
    let turn = m.turn_to(start(), Row::Battery, Page::Used);
    // The largest are not the first ones that are told.
    let apps: Vec<App> = (0..10_000)
        .map(|at| app(&format!("App {at}"), at))
        .collect();
    let all: i64 = (0..10_000).sum();
    let used = Used::Apps {
        total: 5,
        sure: Sure::High,
        apps,
    };
    let ask = number(&turn);
    m.hear(after(10), News::Used { ask, used });
    let Sums::Known(sum) = m.sums() else {
        panic!("a sum")
    };
    assert_eq!((sum.total, sum.lines.len()), (all, APPS + 2));
    assert_eq!(sum.lines[0].who, Who::App(text("App 9999")));
    assert_eq!(sum.lines[4].energy, all - 9_999 - 9_998 - 9_997 - 9_996);
    let last = &sum.lines[APPS + 1];
    let named: i64 = (10_000 - APPS as i64..10_000).sum();
    assert_eq!((&last.who, last.energy), (&Who::Rest, all - named));
}

/// Of many packs those are kept there is room for, and the others are counted.
#[test]
fn of_many_packs_two_are_shown() {
    let told = told_with(|it| it.packs = (0..500).map(pack).collect());
    let mut m = panel_of(told);
    let packs = &m.battery.as_ref().unwrap().packs;
    assert_eq!((packs.len(), packs[1].id), (PACKS, PackId(1)));
    assert_eq!(m.unshown, 500 - PACKS);
    m.hear(after(10), News::Told(told_with(|_| {})));
    assert_eq!(m.unshown, 0);
}

/// Told at the first moment, as the history of a week.
fn week_of(points: Vec<Point>) -> Model {
    let mut m = Model::new(Range::Week, Period::Week);
    let ask = number(&m.hear(start(), News::Told(told())));
    m.hear(start(), News::Past { ask, points });
    m
}

/// A point `minutes` ago, in use without a break.
fn steady(minutes: i64, percent: u32, flow: i64) -> Point {
    Point {
        at: START - minutes * MINUTE,
        used: 9_000 * HOUR - minutes * MINUTE,
        percent,
        flow: Some(flow),
        follows: true,
    }
}

/// `battery.past.window`: the history as the daemon keeps it, a point each minute of the
/// last day and one each quarter of an hour before, is drawn whole.
#[test]
fn a_dense_day_and_a_thin_week_are_kept_whole() {
    let old = (24 * 4 + 1..=7 * 24 * 4).rev().map(|at| at * 15);
    let new = (0..=24 * 60).rev();
    let points = old.chain(new);
    let points: Vec<Point> = points.map(|at| steady(at, 50, -9_000)).collect();
    assert_eq!(points.len(), 2_017);
    let mut m = week_of(points.clone());
    assert_eq!(m.past.as_deref(), Some(&points[..]));
    for (range, count) in [
        (Range::Hours, 6 * 60 + 1),
        (Range::Day, 24 * 60 + 1),
        (Range::Week, points.len()),
    ] {
        m.look_back(range);
        assert_eq!((m.spots().len(), m.line().len()), (count, count));
    }
}

/// `battery.past.window`: a history of any length is held to so many points by its time, so
/// that many points in one hour cost none of another, and what stands out stays.
#[test]
fn a_long_history_is_thinned_by_its_time() {
    // For half an hour, 80 hours ago, it charged; and in the last quarter of an hour the
    // daemon has told far more points than it should.
    let charges = |at: i64| at == 80 * 60 || at == 80 * 60 - 15;
    let week = (1..=7 * 24 * 4).rev().map(|at| at * 15);
    let week = week.map(|at| {
        if charges(at) {
            steady(at, 90, 45_000)
        } else {
            steady(at, 40, -9_000)
        }
    });
    let week: Vec<Point> = week.collect();
    for more in [3_000, 100_000] {
        let more = (1..=more).map(|at| {
            let ms = 15 * MINUTE - at * 15 * MINUTE / more;
            let (at, used) = (START - ms, 9_000 * HOUR - ms);
            Point {
                at,
                used,
                ..steady(0, 40, -9_000)
            }
        });
        let points: Vec<Point> = week.iter().copied().chain(more).collect();
        let m = week_of(points.clone());
        let kept = m.past.as_deref().unwrap();
        assert!(kept.len() < POINTS, "{}", kept.len());
        assert!(
            kept[..672] == week[..],
            "nothing is lost of the other hours"
        );
        assert_eq!(kept.last(), points.last());
        assert_eq!(m.line()[0].0, 7 * 24 * HOUR);
        assert_eq!(m.line().iter().map(|it| it.1).max(), Some(9_000));
        assert!(m.bars().iter().any(|it| it.flow > 0));
    }
}

/// `battery.past.window`: a point each minute for 70 days. In each stretch the highest and
/// the lowest charge and the strongest flows stay, and so do the ends of a time it was off.
#[test]
fn what_stands_out_in_a_long_history_stays() {
    let count = 100_000;
    let points: Vec<Point> = (0..=count)
        .rev()
        .map(|at| match at {
            7_003 => steady(at, 91, -9_000),
            7_002 => steady(at, 12, -9_000),
            7_001 => steady(at, 50, 38_000),
            7_000 => steady(at, 50, -41_000),
            121 => Point {
                follows: false,
                ..steady(at, 44, -9_000)
            },
            _ => steady(at, 50, -9_000),
        })
        .collect();
    let mut m = week_of(points.clone());
    let kept = m.past.clone().unwrap();
    assert!(kept.len() <= MOST, "{}", kept.len());
    for ago in [7_003, 7_002, 7_001, 7_000, 122, 121, 0] {
        let at = START - ago * MINUTE;
        assert!(kept.iter().any(|it| it.at == at), "{ago}");
    }
    assert_eq!(m.width(), 7 * 24 * HOUR);
    // The gap is there, once, and as long as it was.
    for range in [Range::Week, Range::Hours] {
        m.look_back(range);
        let spots = m.spots();
        let off = spots.iter().filter_map(|it| match it {
            Spot::Off { from, to, .. } => Some(to - from),
            _ => None,
        });
        assert_eq!(off.collect::<Vec<_>>(), [MINUTE]);
    }
    // One point each quarter of an hour is not too much: only what no window shows goes.
    let told: Vec<Point> = points.into_iter().step_by(15).collect();
    let m = week_of(told.clone());
    let from = told.len() - 7 * 24 * 4 - 2;
    assert_eq!(m.past.as_deref(), Some(&told[from..]));
}

/// `battery.past.mean`: a bar is the mean over time. Where the daemon has told more points
/// they do not count for more.
#[test]
fn many_points_in_one_hour_do_not_outweigh_another() {
    let old = (1..=8).rev().map(|at| steady(120 + at * 15, 50, -20_000));
    let new = (1..120).rev().map(|at| steady(at, 50, -5_000));
    let mut m = week_of(old.chain(new).collect());
    let mut told = told_with(|it| it.flow = Some(-5_000));
    told.battery.as_mut().unwrap().newest = START;
    m.hear(start(), News::Told(told));
    let bars = m.bars();
    assert_eq!(bars.len(), 1);
    assert!((-13_500..=-11_500).contains(&bars[0].flow), "{bars:?}");
}

/// `battery.used.none`
#[test]
fn nothing_used_is_not_nothing_known() {
    let mut m = panel();
    let turn = m.turn_to(start(), Row::Battery, Page::Used);
    assert_eq!(
        (want(&turn), m.sums()),
        (Want::Used(Period::Week), &Sums::Reading)
    );
    let used = |ask, used| News::Used { ask, used };
    m.hear(start(), used(number(&turn), Used::Adding));
    assert_eq!(m.sums(), &Sums::Adding);
    let turn = m.pass(after(5_000));
    let none = Used::Apps {
        total: 0,
        sure: Sure::Low,
        apps: Vec::new(),
    };
    m.hear(after(5_000), used(number(&turn), none));
    assert_eq!(m.sums(), &Sums::Nothing);
    let turn = m.pass(after(65_000));
    m.hear(after(65_000), used(number(&turn), Used::Failed));
    assert_eq!(m.sums(), &Sums::Failed);
    // Another period is another question.
    m.since(Period::Charge);
    assert_eq!(m.sums(), &Sums::Reading);
    assert_eq!(want(&m.pass(after(65_001))), Want::Used(Period::Charge));
}

// ---- Asking ----

/// `battery.ask.one`
#[test]
fn one_change_of_a_kind_at_a_time() {
    let mut m = panel_of(plugged());
    m.wish(start(), Wish::Protect);
    for wish in [Wish::Once, Wish::Pause, Wish::Calibrate, Wish::Limits(1, 2)] {
        let turn = m.wish(start(), wish);
        assert_eq!(turn.says, Some(Word::Why(Why::Busy)));
        assert!(turn.asks.is_empty());
    }
    // Another kind does not wait.
    assert_eq!(
        want(&m.wish(start(), Wish::Mode(Mode::Saver))),
        Want::Mode(Mode::Saver)
    );
    let turn = m.wish(start(), Wish::Mode(Mode::Balanced));
    assert_eq!(turn.says, Some(Word::Why(Why::Switching(Mode::Saver))));
    assert_eq!(m.mode_end(Mode::Saver), ModeEnd::Asked);
}

/// `battery.ask.offered`
#[test]
fn it_says_why_not() {
    let m = panel();
    assert_eq!(m.why(Wish::Once), Some(Why::PlugFirst));
    assert_eq!(m.why(Wish::Calibrate), Some(Why::PlugFirst));
    assert_eq!(m.why(Wish::Follow), Some(Why::LevelsOn));
    assert_eq!(m.why(Wish::Mode(Mode::Performance)), Some(Why::InUse));
    assert_eq!(m.why(Wish::Stop), Some(Why::NothingToStop));
    assert_eq!(m.why(Wish::Again), Some(Why::NothingFailed));
    assert_eq!(m.why(Wish::Tune(Tune::Graphics, true)), Some(Why::NoTune));
    let m = panel_of(told_with(|b| b.plugged = true));
    assert_eq!(m.why(Wish::Once), Some(Why::NoLimitOn));
    let m = panel_of(told_with(|b| b.packs[0].limits = None));
    assert_eq!(m.why(Wish::Protect), Some(Why::NoLimits));
    let mut told = plugged();
    told.battery.as_mut().unwrap().packs[0].calibrates = Some(Phase::Draining);
    told.sleep.awake = true;
    let m = panel_of(told);
    assert_eq!(m.why(Wish::Protect), Some(Why::Calibrating));
    assert_eq!((m.why(Wish::Calibrate), m.why(Wish::Stop)), (None, None));
    assert_eq!(m.why(Wish::Rest(Rest::Suspend)), Some(Why::Awake));
    assert_eq!(m.why(Wish::Rest(Rest::Lock)), None);
    let mut told = common::told();
    told.sleep.hibernate = Can::No;
    told.dozes = false;
    let mut m = panel_of(told);
    let cannot = Some(Why::Cannot(Rest::Hibernate));
    assert_eq!(m.why(Wish::Rest(Rest::Hibernate)), cannot);
    assert_eq!(m.why(Wish::Idle(common::idle())), Some(Why::NoIdle));
    assert_eq!(m.times(), Some(common::idle()), "what is written is shown");
    m.hold_idle(false, Hand::Suspend);
    assert!(m.draft.is_none(), "but nobody can move it");
}

/// `battery.ask.truth`
#[test]
fn it_is_done_when_the_daemon_shows_it() {
    let mut now = plugged();
    let mut m = panel_of(now.clone());
    let turn = m.wish(start(), Wish::Protect);
    let off = want(&turn);
    assert_eq!(turn.says, None);
    assert!(m.is_protected(), "not yet");
    let turn = m.hear(start(), answer(number(&turn), Reply::Done));
    assert_eq!(turn.says, None);
    done(&mut now, &off);
    let turn = m.hear(start(), News::Told(now));
    assert_eq!(turn.says, Some(Word::Done(off)));
    assert!(!m.is_protected() && !m.is_busy(Kind::Battery));
}

/// `battery.ask.end`
#[test]
fn every_wait_ends() {
    let mut m = panel_of(plugged());
    m.wish(start(), Wish::Pause);
    m.wish(start(), Wish::Awake);
    m.wish(start(), Wish::Read);
    m.wish(start(), Wish::Rest(Rest::Lock));
    assert_eq!(m.errands.len(), 4);
    m.pass(after(ANSWER_MS));
    assert_eq!(m.errands.len(), 1, "a battery may take longer");
    m.pass(after(WORK_MS));
    assert!(m.errands.is_empty());
}

/// `battery.ask.unknown`
#[test]
fn no_answer_is_not_a_no() {
    let mut m = panel();
    m.wish(start(), Wish::Rest(Rest::Suspend));
    assert_eq!(m.rest_end(Rest::Suspend), RestEnd::Asked);
    let turn = m.pass(after(ANSWER_MS));
    let suspend = Want::Rest(Rest::Suspend);
    assert_eq!(turn.says, Some(Word::Failed(suspend, true)));
    assert!(turn.asks.is_empty());
    assert_eq!(m.bottom(), Bottom::Unknown(suspend));
    assert_eq!(m.rest_end(Rest::Suspend), RestEnd::NotKnown);
    assert_eq!(m.why(Wish::Rest(Rest::Suspend)), Some(Why::Unanswered));
    // What the daemon is at has no end by the clock.
    let mut m = panel();
    m.wish(start(), Wish::Rest(Rest::Suspend));
    let mut told = told();
    told.sleep.doing = Some(Rest::Suspend);
    m.hear(after(10), News::Told(told.clone()));
    m.pass(after(ANSWER_MS * 10));
    assert_eq!(m.resting(), Some(Rest::Suspend));
    told.sleep.doing = None;
    let turn = m.hear(after(ANSWER_MS * 11), News::Told(told));
    assert_eq!((turn.says, m.due()), (None, Some(m.now.ms + SHOW_MS)));
}

/// `battery.ask.again`
#[test]
fn trying_again_is_the_same() {
    let mut m = panel();
    let mut times = idle();
    times.battery.more = 90;
    let turn = m.wish(start(), Wish::Idle(times));
    assert_eq!(m.times(), Some(times), "it is shown at once");
    m.hear(start(), answer(number(&turn), Reply::Refused));
    assert_eq!(m.times(), Some(idle()), "and what holds after that");
    let turn = m.wish(start(), Wish::Again);
    assert_eq!(want(&turn), Want::Idle(times));
    m.hear(start(), answer(number(&turn), Reply::Refused));
    let turn = m.wish(start(), Wish::Drop);
    assert!(turn.asks.is_empty());
    assert_eq!(turn.says, Some(Word::Dropped(Want::Idle(times), false)));
    assert_eq!(m.failure(), None);
    // A level that could not switch the mode.
    let mut told = told_with(|b| b.percent = 15);
    told.modes.as_mut().unwrap().stuck = true;
    let mut m = panel_of(told);
    assert_eq!(m.bottom(), Bottom::Stuck(Mode::Balanced));
    assert_eq!(m.by_charge(), ByCharge::Failed);
    assert_eq!(want(&m.clone().wish(start(), Wish::Again)), Want::Follow);
    // To leave it as it is asks for something too, so not while the daemon is away.
    let mut away = m.clone();
    away.hear(start(), News::Down);
    let turn = away.wish(start(), Wish::Drop);
    assert_eq!(
        (turn.asks.len(), turn.says),
        (0, Some(Word::Why(Why::Away)))
    );
    assert_eq!(
        want(&m.wish(start(), Wish::Drop)),
        Want::Mode(Mode::Performance)
    );
}

// ---- The countdown ----

fn counting(seconds: u32) -> Told {
    let mut told = told_with(|b| b.percent = 4);
    told.sleep.counts = Some(seconds);
    told
}

/// `battery.count.cancel`
#[test]
fn it_can_be_cancelled_from_everywhere() {
    let m = panel_of(counting(42));
    let all = everywhere(&m);
    assert_eq!(all.len(), 7 + 7 + 2);
    for (row, page) in all {
        for wish in [Wish::Calibrate, Wish::Stop] {
            let mut m = m.clone();
            m.turn_to(start(), row, page);
            assert_eq!(m.bottom(), Bottom::Counts(42));
            let turn = m.wish(start(), wish);
            assert!(turn.asks.iter().any(|ask| ask.want == Want::Spare));
        }
    }
}

/// `battery.count.still`
#[test]
fn it_only_counts_down() {
    let mut m = panel_of(counting(42));
    m.pass(after(10_400));
    assert_eq!(m.counts(), Some(32));
    m.hear(after(10_500), News::Told(counting(33)));
    assert_eq!(m.counts(), Some(32), "a message takes its time");
    m.hear(after(10_600), News::Told(counting(20)));
    assert_eq!(m.counts(), Some(20));
    m.hear(after(10_700), News::Told(counting(60)));
    assert_eq!(m.counts(), Some(20));
    m.hear(after(10_800), News::Told(told()));
    assert_eq!(m.counts(), None);
    m.hear(after(10_900), News::Told(counting(60)));
    assert_eq!(m.counts(), Some(60), "another one");
}

/// `battery.count.daemon`
#[test]
fn the_daemon_hibernates_and_not_the_panel() {
    let mut m = panel_of(counting(2));
    let turn = m.pass(after(2_000));
    assert_eq!((turn.says, turn.asks.len()), (Some(Word::TimeUp), 0));
    assert!(m.counts().is_none() && m.ended);
    assert!(m.pass(after(9_000)).asks.is_empty());
}

// ---- The rest ----

/// `battery.mode.wait`
#[test]
fn levels_that_wait_do_not_switch() {
    let mut told = told_with(|b| b.percent = 15);
    told.modes.as_mut().unwrap().follows = false;
    let mut m = panel_of(told);
    assert!(m.levels_wait() && m.is_mode_odd());
    assert_eq!(m.by_charge(), ByCharge::Waits);
    assert_eq!(m.mode_wanted(), Some(Mode::Performance));
    let waits: Vec<bool> = m.bands().iter().map(|band| band.waits).collect();
    assert_eq!(waits, [false, true, true]);
    assert_eq!(want(&m.wish(start(), Wish::Follow)), Want::Follow);
    assert_eq!(m.mode_end(Mode::Balanced), ModeEnd::Asked);
}

/// `battery.clock.quiet`
#[test]
fn after_a_call_nothing_is_due() {
    let mut m = panel();
    assert_eq!(m.due(), Some(m.now.ms + 60_000), "the next minute");
    m.shut();
    assert_eq!(m.due(), None);
    m.wish(start(), Wish::Awake);
    assert_eq!(m.due(), Some(m.now.ms + ANSWER_MS));
    let mut m = panel_of(counting(42));
    m.pass(after(400));
    assert_eq!(m.due(), Some(start().ms + 1_000), "when it shows 41");
}

/// `battery.clock.back`
#[test]
fn a_clock_that_is_set_breaks_nothing() {
    let mut m = panel();
    let mut now = after(1_000);
    now.utc -= 5 * HOUR;
    now.ms -= 500_000;
    m.pass(now);
    assert_eq!((m.now.ms, m.age()), (start().ms, 0));
    assert!(m.left().unwrap() > 0);
    assert!(!m.line().is_empty() || m.recorded() != Recorded::Known);
    now.utc += 9_000 * HOUR;
    m.pass(now);
    assert!(m.is_old() && m.end().is_none());
    // Half an hour of use was seen, and two times it may have been off.
    assert_eq!(m.width(), HOUR + 10 * MINUTE);
}

/// `battery.down.moment`
#[test]
fn a_daemon_that_is_only_started_again_is_not_missed() {
    let mut m = panel_of(plugged());
    let turn = m.wish(start(), Wish::Protect);
    let off = want(&turn);
    let shown = m.battery.clone();
    let turn = m.hear(start(), News::Down);
    assert_eq!((turn.says, turn.asks.len()), (None, 0));
    let turn = m.pass(after(GONE_MS - 1));
    assert_eq!(turn.says, None);
    assert_eq!(m.battery, shown, "what was told last is still there");
    assert_eq!(m.why(Wish::Awake), Some(Why::Away), "nobody would hear it");
    // A second notice does not make the moment longer.
    m.hear(after(GONE_MS - 1), News::Down);
    assert_eq!(m.due(), Some(start().ms + GONE_MS));
    // It is back, and its first message shows that the wish was done.
    let mut now = plugged();
    done(&mut now, &off);
    let turn = m.hear(after(GONE_MS - 1), News::Told(now));
    assert_eq!(turn.says, Some(Word::Done(off)));
    assert_eq!(want(&turn), Want::Past, "the history is read anew");
    assert_eq!(m.why(Wish::Awake), None);
    m.pass(after(GONE_MS));
    assert!(!m.is_down());
    // Before anything was told there is nothing to keep.
    let mut m = Model::new(Range::Hours, Period::Week);
    assert_eq!(m.hear(start(), News::Down).says, Some(Word::Gone));
    assert!(m.is_down());
}

/// `battery.down.quiet`
#[test]
fn a_daemon_that_is_away_is_not_asked() {
    let mut m = panel_of(plugged());
    m.wish(start(), Wish::Pause);
    m.hear(start(), News::Down);
    let turn = m.pass(after(GONE_MS));
    assert_eq!(turn.says, Some(Word::Gone));
    assert!(m.errands.is_empty());
    assert_eq!(m.bottom(), Bottom::Down);
    assert_eq!(m.why(Wish::Protect), Some(Why::Down));
    assert!(m.turn_to(start(), Row::Battery, Page::Used).asks.is_empty());
    assert_eq!(want(&m.wish(start(), Wish::Read)), Want::Read);
    let turn = m.hear(start(), News::Told(plugged()));
    assert_eq!(turn.says, Some(Word::Back));
}

/// Large numbers are numbers too, and no hand goes beyond the last one.
#[test]
fn no_sum_runs_over() {
    let much = 10_i64.pow(17);
    assert_eq!(percent_of(much, much), 100);
    assert_eq!(percent_of(much / 2, much), 50);
    assert_eq!(percent_of(i64::MAX, i64::MAX), 100);
    assert_eq!((percent_of(2, 3), percent_of(-2, 3)), (67, -67));
    assert_eq!(stop_within(50, 100), 100);
    let mut m = panel();
    m.hold_line(Line::Resume);
    typed(&mut m, "100");
    m.key(Key::Left, false);
    m.drag_line(50);
    assert!(m.rule().is_some());
    let Some(Draft::Limits(draft)) = m.draft else {
        panic!("limits")
    };
    assert_eq!((draft.resume, draft.stop), (Some(100), Some(100)));
}

/// `battery.past.mean`: nothing that flowed is left out.
#[test]
fn every_flow_is_in_a_bar() {
    let mut m = panel();
    let hear = |m: &mut Model, range, minutes: &[i64]| {
        let points = minutes.iter().map(|at| point(*at, 70, -12_000));
        past(m, points.collect());
        m.look_back(range);
        let bars = m.bars();
        for minutes in minutes {
            let ago = minutes * MINUTE;
            let is_in = |bar: &battery_core::past::Bar| bar.from >= ago && ago >= bar.to;
            assert!(bars.iter().any(is_in), "{minutes}: {bars:?}");
        }
        bars
    };
    // One bar of four hours, and the rest of the axis.
    let bars = hear(&mut m, Range::Week, &[470, 300, 10]);
    let ends: Vec<_> = bars.iter().map(|bar| (bar.from, bar.to)).collect();
    assert_eq!(ends, [(470 * MINUTE, 4 * HOUR), (4 * HOUR, 0)]);
    // What is too little for a bar of its own belongs to the one beside it.
    let bars = hear(&mut m, Range::Week, &[250, 10]);
    assert_eq!((bars.len(), bars[0].from), (1, 250 * MINUTE));
    // The left edge itself.
    let bars = hear(&mut m, Range::Hours, &[360, 10]);
    assert_eq!(bars[0].from, 6 * HOUR);
}

/// What is read again is all read again, also right after the panel has begun.
#[test]
fn reading_again_reads_the_energy_too() {
    let at = |ms| Now { ms, ..start() };
    let mut m = Model::new(Range::Hours, Period::Week);
    let turn = m.hear(at(100), News::Told(told()));
    let ask = number(&turn);
    m.hear(
        at(110),
        News::Past {
            ask,
            points: Vec::new(),
        },
    );
    m.open(at(200));
    let used = |ask| News::Used {
        ask,
        used: Used::Failed,
    };
    let turn = m.turn_to(at(10_000), Row::Battery, Page::Used);
    m.hear(at(10_100), used(number(&turn)));
    let turn = m.wish(at(10_200), Wish::Read);
    let turn = m.hear(at(10_300), answer(number(&turn), Reply::Done));
    assert_eq!(turn.says, Some(Word::Read));
    assert_eq!(want(&turn), Want::Used(Period::Week));
    m.hear(at(10_400), used(number(&turn)));
    // Nobody looks: it is read when somebody does.
    m.turn_to(at(10_500), Row::Battery, Page::First);
    let turn = m.wish(at(10_600), Wish::Read);
    assert!(
        m.hear(at(10_700), answer(number(&turn), Reply::Done))
            .asks
            .is_empty()
    );
    let turn = m.turn_to(at(10_800), Row::Battery, Page::Used);
    assert_eq!(want(&turn), Want::Used(Period::Week));
}

/// A tab that a row does not have is not opened, nor a row that is not there.
#[test]
fn nothing_is_opened_that_is_not_there() {
    let mut m = panel();
    m.turn_to(start(), Row::Rest(Rest::Lock), Page::Levels);
    assert_eq!(m.page, Page::Levels);
    m.turn_to(start(), Row::Rest(Rest::Lock), Page::Health);
    assert_eq!(m.page, Page::First);
    let mut told = told();
    told.battery = None;
    let mut m = panel_of(told);
    m.turn_to(start(), Row::Rest(Rest::Lock), Page::Levels);
    assert_eq!(m.page, Page::First);
    m.turn_to(start(), Row::Battery, Page::First);
    assert_eq!(m.row, Row::Rest(Rest::Lock));
}

/// `battery.ask.truth`: that the daemon was at it does not say what became of it.
#[test]
fn what_was_begun_is_not_done_before_the_answer() {
    let mut told = told();
    told.sleep.hibernate = Can::Asks;
    let mut m = panel_of(told.clone());
    let turn = m.wish(start(), Wish::Rest(Rest::Hibernate));
    let (ask, hibernate) = (number(&turn), want(&turn));
    (told.sleep.doing, told.sleep.password) = (Some(Rest::Hibernate), true);
    m.hear(after(10), News::Told(told.clone()));
    // The question for the password was closed.
    (told.sleep.doing, told.sleep.password) = (None, false);
    let turn = m.hear(after(60_000), News::Told(told));
    assert_eq!(turn.says, None);
    let hears = |reply| m.clone().hear(after(60_010), answer(ask, reply)).says;
    assert_eq!(hears(Reply::Done), Some(Word::Done(hibernate)));
    let refused = Some(Word::Failed(hibernate, false));
    assert_eq!(hears(Reply::Refused), refused);
    let turn = m.pass(after(60_000 + SHOW_MS));
    assert_eq!(turn.says, Some(Word::Failed(hibernate, true)));
    // It has answered, but is still at it.
    let mut m = panel();
    let turn = m.wish(start(), Wish::Rest(Rest::Lock));
    let (ask, lock) = (number(&turn), want(&turn));
    let mut told = common::told();
    told.sleep.doing = Some(Rest::Lock);
    m.hear(after(10), News::Told(told.clone()));
    assert_eq!(m.hear(after(20), answer(ask, Reply::Done)).says, None);
    assert_eq!(m.pass(after(ANSWER_MS * 10)).says, None);
    told.sleep.doing = None;
    let turn = m.hear(after(ANSWER_MS * 11), News::Told(told));
    assert_eq!(turn.says, Some(Word::Done(lock)));
}

/// `battery.idle.valid`: from the last key on, not from suspending.
#[test]
fn it_does_not_hibernate_after_more_than_seven_days() {
    let mut told = told();
    let days = |suspend, more| Span { suspend, more };
    told.idle.as_mut().unwrap().battery = days(720, 60);
    let mut m = panel_of(told.clone());
    m.hold_idle(false, Hand::Hibernate);
    typed(&mut m, "10800");
    assert_eq!(m.rule(), Some(Rule::SevenDays));
    m.key(Key::Back, false);
    typed(&mut m, "1");
    // 1081 minutes.
    m.put_back();
    typed(&mut m, "10080");
    assert_eq!((m.rule(), m.draft_want().is_some()), (None, true));
    let long = Wish::Idle(Idle {
        battery: days(720, 10_000),
        ..idle()
    });
    assert_eq!(m.why(long), Some(Why::NoNumber(Wrong::Times)));
    // There is no time left after the first one.
    told.idle.as_mut().unwrap().battery = days(10_080, 0);
    let mut m = panel_of(told.clone());
    m.hold_idle(false, Hand::Hibernate);
    m.drag_idle(720);
    assert!(!m.is_changed());
    // The daemon takes each time by itself. What it has is shown and does not stand in
    // the way of something else.
    told.idle.as_mut().unwrap().battery = days(10_080, 10_080);
    let mut m = panel_of(told.clone());
    let lid = Idle {
        lid: Lid::Lock,
        ..told.idle.unwrap()
    };
    assert_eq!(m.why(Wish::Idle(lid)), None);
    m.hold_idle(false, Hand::Suspend);
    assert_eq!(m.rule(), None);
    m.drag_idle(720);
    let Some(Want::Idle(idle)) = m.draft_want() else {
        panic!("times")
    };
    assert_eq!(idle.battery, days(720, 9_360));
}

/// `battery.end.levels`
#[test]
fn what_is_due_by_now_does_not_come() {
    let ends = |seconds, percent| {
        told_with(|b| {
            b.percent = percent;
            b.outlook = Outlook::Ends { target: 0, seconds };
        })
    };
    assert!(panel_of(ends(0, 1)).ahead().is_empty());
    // 22% now, and low after 6 of 66 seconds.
    let mut m = panel_of(ends(66, 22));
    assert_eq!(m.ahead()[0].mile, Mile::Low);
    m.pass(after(6_000));
    assert_eq!(m.ahead()[0].mile, Mile::Critical);
    assert_eq!((m.reaches(20), m.reaches(10).is_some()), (None, true));
    m.pass(after(90_000));
    assert!(!m.is_old() && m.ahead().is_empty());
    assert_eq!(m.left(), Some(0));
}

/// `battery.known.absurd`
#[test]
fn what_no_daemon_can_have_set_is_not_known() {
    let usual = sleep().reserve.unwrap();
    for odd in [
        Reserve { at: 150, ..usual },
        Reserve { at: 0, ..usual },
        Reserve { warn: 10, ..usual },
    ] {
        let mut told = told();
        told.sleep.reserve = Some(odd);
        let mut m = panel_of(told);
        assert_eq!(m.reserve(), None, "{odd:?}");
        assert_eq!(m.reserve_guard(), Guard::NotKnown);
        assert!(m.ahead().iter().all(|a| a.mile != Mile::Hibernate));
        m.hold_line(Line::Hibernate);
        assert_eq!(m.draft, None);
        let reserve = Wish::Reserve(usual);
        assert_eq!(m.why(reserve), Some(Why::NotKnown));
        assert_eq!(m.why(Wish::Levels(levels())), None);
    }
    let mut told = told();
    told.idle.as_mut().unwrap().battery.suspend = 20_000;
    let mut m = panel_of(told);
    assert_eq!(m.times(), None);
    m.hold_idle(false, Hand::Suspend);
    assert_eq!(m.draft, None);
    assert_eq!(m.why(Wish::Idle(idle())), Some(Why::NoIdle));
}

/// `battery.ask.offered`, with a choice that is open while the news comes.
#[test]
fn the_lid_is_not_told_to_do_what_the_computer_cannot() {
    let lid = |lid| Wish::Idle(Idle { lid, ..idle() });
    let mut told = told();
    told.sleep.hibernate = Can::No;
    let no = Some(Why::Cannot(Rest::Hibernate));
    let m = panel_of(told.clone());
    assert_eq!(m.why(lid(Lid::Hibernate)), no);
    assert_eq!(m.why(lid(Lid::Both)), no);
    assert_eq!(m.why(lid(Lid::Lock)), None);
    // What it was told before stands in no other change's way.
    told.idle.as_mut().unwrap().lid = Lid::Both;
    let m = panel_of(told.clone());
    let mut times = told.idle.unwrap();
    times.battery.suspend = 45;
    assert_eq!(m.why(Wish::Idle(times)), None);
    told.sleep.suspend = Can::No;
    let m = panel_of(told);
    let no = Some(Why::Cannot(Rest::Suspend));
    assert_eq!(m.why(lid(Lid::Suspend)), no);
    // The same with a level and the modes.
    let mut told = common::told();
    told.modes = None;
    let m = panel_of(told);
    let mut to = levels();
    to.full = false;
    assert_eq!(m.why(Wish::Levels(to)), None);
    to.low.does = Does::Use(Mode::Performance);
    assert_eq!(m.why(Wish::Levels(to)), Some(Why::NoModes));
}

/// `battery.known.none`: also of a battery that is taken out while its levels are saved.
#[test]
fn a_battery_that_is_gone_has_no_levels() {
    let mut m = panel();
    let mut to = levels();
    to.low.at = 30;
    m.wish(start(), Wish::Levels(to));
    assert_eq!(m.levels(), Some(to));
    let mut told = told();
    told.battery = None;
    m.hear(start(), News::Told(told));
    assert_eq!((m.levels(), m.level_at(Line::Low)), (None, None));
}

/// `battery.ask.truth`, `battery.down.moment`: what was answered stays answered.
#[test]
fn what_was_answered_stays_so_while_the_daemon_is_away() {
    let mut told = told();
    let mut m = panel();
    let turn = m.wish(start(), Wish::Rest(Rest::Suspend));
    let (ask, suspend) = (number(&turn), want(&turn));
    told.sleep.doing = Some(Rest::Suspend);
    m.hear(after(10), News::Told(told.clone()));
    assert_eq!(m.hear(after(20), answer(ask, Reply::Done)).says, None);
    // The first answer counts.
    let turn = m.hear(after(25), answer(ask, Reply::Unknown));
    assert_eq!((turn.says, m.trouble), (None, None));
    m.hear(after(30), News::Down);
    told.sleep.doing = None;
    let turn = m.hear(after(500), News::Told(told));
    assert_eq!(turn.says, Some(Word::Done(suspend)));
    assert!(!m.is_busy(Kind::Rest));
}

/// `battery.known.absurd`, also while an earlier change of it is under way.
#[test]
fn what_is_not_known_any_more_is_not_what_was_asked_for() {
    let usual = sleep().reserve.unwrap();
    let mut told = told();
    let mut m = panel();
    let turn = m.wish(start(), Wish::Reserve(Reserve { at: 6, ..usual }));
    assert_eq!(turn.asks.len(), 1);
    told.sleep.reserve = Some(Reserve { at: 150, ..usual });
    m.hear(after(10), News::Told(told));
    assert_eq!(m.reserve(), None);
    assert_eq!(m.reserve_guard(), Guard::NotKnown);
    assert!(m.ahead().iter().all(|it| it.mile != Mile::Hibernate));
}

/// `battery.ask.offered`, with the level in the hand while the news comes.
#[test]
fn a_hibernating_level_that_cannot_be_set_is_not_held() {
    let not_known = |told: &mut Told| told.sleep.reserve = None;
    let cannot = |told: &mut Told| told.sleep.hibernate = Can::No;
    for change in [not_known, cannot] {
        let mut told = told();
        let mut m = panel();
        m.hold_line(Line::Hibernate);
        m.drag_line(6);
        assert!(m.draft_want().is_some());
        change(&mut told);
        let level = told.sleep.reserve.map(|it| it.at);
        m.hear(after(10), News::Told(told));
        assert_eq!((m.draft, m.draft_want()), (None, None));
        assert_eq!(m.line_at(Line::Hibernate), level);
        m.hold_line(Line::Hibernate);
        assert_eq!(m.draft, None);
        // The others do not depend on it.
        m.hold_line(Line::Low);
        assert!(m.draft.is_some());
    }
}

/// `battery.limits.valid`: no step leads to a number that cannot be.
#[test]
fn resume_stays_below_a_hundred_whatever_stop_is() {
    let mut m = panel();
    m.hold_line(Line::Stop);
    typed(&mut m, "500");
    m.key(Key::Left, false);
    for _ in 0..12 {
        m.key(Key::Up, true);
    }
    let Some(Draft::Limits(draft)) = m.draft else {
        panic!("limits")
    };
    assert_eq!((draft.resume, draft.stop), (Some(99), Some(500)));
    assert_eq!(m.rule(), Some(Rule::Stop));
}

/// `battery.clock.quiet`: the energy of the other period waited for this answer.
#[test]
fn the_other_period_is_asked_for_as_soon_as_this_one_is_answered() {
    let mut m = panel();
    let turn = m.turn_to(start(), Row::Battery, Page::Used);
    let ask = number(&turn);
    m.since(Period::Charge);
    let turn = m.hear(after(10), answer(ask, Reply::Unknown));
    assert_eq!(want(&turn), Want::Used(Period::Charge));
}

/// `battery.ask.end`: an answer about something else leaves a request as it is.
#[test]
fn an_answer_of_another_kind_is_none() {
    let mut m = panel();
    let turn = m.turn_to(start(), Row::Battery, Page::Used);
    let ask = number(&turn);
    let past = m.past.clone();
    let points = Vec::new();
    m.hear(after(10), News::Past { ask, points });
    assert!(m.is_busy(Kind::Used) && m.past == past);
}

/// `battery.ask.offered`: what the next moment would drop is not taken.
#[test]
fn nothing_is_held_that_is_not_there() {
    let mut told = told();
    told.battery = None;
    let mut m = panel_of(told);
    m.hold_moment();
    assert_eq!(m.draft, None);
    m.hold_line(Line::Hibernate);
    assert_eq!(m.draft, None);
    let calibrates = Some(Phase::Draining);
    let mut m = panel_of(told_with(|it| it.packs[0].calibrates = calibrates));
    m.hold_line(Line::Stop);
    assert_eq!(m.draft, None);
}

/// `battery.ask.offered`: the line of the energy goes with the energy.
#[test]
fn a_row_of_the_energy_is_not_held_without_the_energy() {
    let mut m = panel();
    let turn = m.turn_to(start(), Row::Battery, Page::Used);
    let used = Used::Apps {
        total: 9_000,
        sure: Sure::High,
        apps: vec![app("Tidewater", 5_000)],
    };
    let ask = number(&turn);
    m.hear(after(10), News::Used { ask, used });
    m.hold_app();
    assert!(m.draft.is_some());
    // It is old, and is asked for again.
    let due = m.sums_at().unwrap() - start().ms;
    let ask = number(&m.pass(after(due)));
    m.hear(after(due + 10), answer(ask, Reply::Refused));
    assert_eq!(m.draft, None);
}

/// `battery.past.walk`: the way ahead has fewer places at once when a level is taken off it.
#[test]
fn the_marker_is_on_the_way_ahead_when_that_gets_shorter() {
    let mut m = panel();
    m.look_back(Range::Day);
    m.hold_moment();
    for _ in 0..m.places() {
        m.key(Key::Right, false);
    }
    let mut fewer = levels();
    (fewer.low.on, fewer.critical.on) = (false, false);
    m.wish(start(), Wish::Levels(fewer));
    let Some(Draft::Moment(place)) = m.draft else {
        panic!("a place")
    };
    assert_eq!(place, m.places() - 1);
}

/// `battery.known.none`: a history that nobody has told is not an empty one, and it is
/// asked for again.
#[test]
fn a_history_that_did_not_come_is_asked_for_again() {
    let bare = Model::new(Range::Hours, Period::Week);
    for reply in [Some(Reply::Unknown), Some(Reply::Refused), None] {
        let mut m = bare.clone();
        m.open(start());
        let ask = number(&m.hear(start(), News::Told(told())));
        assert_eq!(m.recorded(), Recorded::Reading);
        let wait = match reply {
            Some(reply) => {
                m.hear(after(10), answer(ask, reply));
                10
            }
            None => ANSWER_MS,
        };
        m.pass(after(wait));
        assert_eq!(m.recorded(), Recorded::NotKnown);
        // Not at once, and not by the way of another message either.
        let turn = m.hear(after(wait + 10), News::Told(told()));
        assert_eq!(turn.asks, []);
        let due = after(wait + PAST_MS);
        assert!(m.due().is_some_and(|it| it <= due.ms));
        let turn = m.pass(due);
        assert_eq!(want(&turn), Want::Past);
        // Until that is answered it is still not known.
        assert_eq!(m.recorded(), Recorded::NotKnown);
        let (ask, points) = (number(&turn), Vec::new());
        m.hear(after(wait + PAST_MS + 10), News::Past { ask, points });
        assert_eq!(m.recorded(), Recorded::Nothing);
        assert_eq!(m.pass(after(wait + PAST_MS * 3)).asks, []);
        // Nobody looks: then it waits until somebody does.
        let mut m = bare.clone();
        m.open(start());
        let ask = number(&m.hear(start(), News::Told(told())));
        m.hear(after(10), answer(ask, Reply::Unknown));
        m.shut();
        assert_eq!(m.pass(after(PAST_MS * 5)).asks, []);
        assert_eq!(want(&m.open(after(PAST_MS * 6))), Want::Past);
    }
}

/// Section 3 of `SPECS.md`: what others have written is not kept at any length.
#[test]
fn a_text_from_outside_is_not_longer_than_there_is_use_for() {
    let long = || text(&"Paper Boat ".repeat(500));
    let mut told = told_with(|it| {
        let pack = &mut it.packs[0];
        (pack.key, pack.maker, pack.serial) = (long(), long(), long());
    });
    told.modes.as_mut().unwrap().held = Some(Hold {
        app: long(),
        mode: Mode::Saver,
    });
    told.sleep.block = Some(Block {
        app: long(),
        why: long(),
    });
    let mut m = panel_of(told);
    let turn = m.turn_to(start(), Row::Battery, Page::Used);
    let used = Used::Apps {
        total: 9_000,
        sure: Sure::High,
        apps: vec![App {
            name: long(),
            energy: 5_000,
        }],
    };
    let ask = number(&turn);
    m.hear(after(10), News::Used { ask, used });
    let pack = &m.battery.as_ref().unwrap().packs[0];
    let block = m.sleep.as_ref().unwrap().block.as_ref().unwrap();
    let held = m.modes.as_ref().unwrap().held.as_ref().unwrap();
    let Sums::Known(sum) = m.sums() else {
        panic!("a sum")
    };
    let Who::App(name) = &sum.lines[0].who else {
        panic!("an application")
    };
    let all = [
        &pack.key,
        &pack.maker,
        &pack.serial,
        &block.app,
        &block.why,
        &held.app,
        name,
    ];
    for text in all {
        assert_eq!((text.len(), text.last()), (LONGEST, Some(&u32::from('…'))));
        assert_eq!(text[..LONGEST - 1], long()[..LONGEST - 1]);
    }
    let mut whole = text(&"a".repeat(LONGEST));
    shorten(&mut whole);
    assert_eq!(whole, text(&"a".repeat(LONGEST)));
}
