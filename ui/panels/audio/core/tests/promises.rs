//! The promises of `../../SPECS.md`, section 4, one test for each.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod common;

use audio_core::gate::Gate;
use audio_core::hand::{By, LevelKey, Touch};
use audio_core::level;
use audio_core::model::{
    ANSWER_MS, Doing, GUARD_MS, Goes, LONGEST_KEY, LOST_MS, Model, SHOW_MS, Service, Thing,
};
use audio_core::news::Turn;
use audio_core::seam::*;
use audio_core::seats::window;
use audio_core::show::{Bottom, End, Pin, Stage, Why, Word};
use audio_core::text::LONGEST;
use audio_core::twin::Twin;
use audio_core::wish::{Walk, Wish};
use common::*;

/// Presses a key that has to be refused, and says why it was.
fn refused(m: &mut Model, ms: u64, wish: Wish) -> Why {
    let turn = m.wish(at(ms), wish);
    assert_eq!(turn.asks, vec![], "{wish:?} was asked for");
    match said(&turn) {
        Some(Word::Why(why)) => *why,
        other => panic!("{wish:?} was not refused: {other:?}"),
    }
}

// ---- Levels ----

/// `audio.level.unknown`
#[test]
fn a_level_that_was_not_told_is_not_nothing() {
    for odd in [None, Some(-1), Some(4000), Some(i64::MAX), Some(i64::MIN)] {
        let mut m = panel_of(with(room(), "Box", |it| it.level = odd));
        let id = id_of(&m, "Box");
        assert_eq!(m.level(id), None);
        assert_eq!(m.end(m.this().unwrap()), End::Level(None));
        m.take(at(0));
        assert_eq!(m.hand, None, "there is nothing to take into the hand");
        for wish in [Wish::Quieter, Wish::Louder, Wish::Level] {
            assert_eq!(refused(&mut m, 1, wish), Why::NoLevel);
        }
    }
    assert_eq!(level::known(Some(0)), Some(0));
    assert_eq!(level::known(Some(130)), Some(130));
}

/// `audio.level.range`
#[test]
fn the_panel_asks_for_0_to_100() {
    let mut m = panel_of(with(room(), "Box", |it| it.level = Some(97)));
    let turn = m.wish(at(1), Wish::Louder);
    assert_eq!(level_of(&turn), 100);
    let mut m = panel_of(with(room(), "Box", |it| it.level = Some(3)));
    let turn = m.wish(at(1), Wish::Quieter);
    assert_eq!(level_of(&turn), 0);
}

fn level_of(turn: &Turn) -> u32 {
    match only(turn).want {
        Want::Level { to, .. } => to,
        ref other => panic!("no level: {other:?}"),
    }
}

/// `audio.level.range`, also for what comes back from above that, and waits for an answer.
#[test]
fn what_was_above_100_comes_back_to_100() {
    let mut m = panel_of(with(room(), "Box", |it| it.level = Some(130)));
    let id = id_of(&m, "Box");
    m.take(at(0));
    let first = key(&mut m, down());
    key(&mut m, down());
    assert_eq!((level_of(&first), m.level(id)), (100, Some(95)));
    give_back(&mut m);
    assert_eq!(m.bottom(), Bottom::Asking(100));
    let next = done(&mut m, 1, &first);
    assert_eq!(level_of(&next), 100);
    let turn = m.hear(at(2), &answer(only(&next).number, Reply::Unknown));
    let unsure = Word::LevelUnsure(text("Box"), 100);
    assert_eq!(said(&turn), Some(&unsure));

    // It is there already.
    let mut m = panel_of(with(room(), "Box", |it| it.level = Some(130)));
    m.take(at(0));
    let turn = key(&mut m, down());
    done(&mut m, 1, &turn);
    tell(&mut m, 2, with(room(), "Box", |it| it.level = Some(100)));
    assert_eq!(give_back(&mut m), Turn::nothing());
}

/// `audio.level.step`
#[test]
fn louder_is_not_quieter_above_100() {
    let mut m = panel_of(with(room(), "Box", |it| it.level = Some(130)));
    assert_eq!(m.level(id_of(&m, "Box")), Some(130), "it is shown as it is");
    assert_eq!(refused(&mut m, 1, Wish::Louder), Why::AtMost);
    let turn = m.wish(at(2), Wish::Quieter);
    assert_eq!(level_of(&turn), 100);
    assert_eq!(level::louder(130, 5), 130);
    assert_eq!(level::quieter(130, 20), 100);
    assert_eq!(level::quieter(3, 5), 0);
}

/// `audio.level.step`, `fan.hand.keeps`: a level above 100% in the hand.
#[test]
fn the_hand_does_not_lower_what_is_above_100_by_itself() {
    let held = |muted| {
        let loud = |it: &mut Told| (it.level, it.muted) = (Some(130), Some(muted));
        let mut m = panel_of(with(room(), "Box", loud));
        m.take(at(0));
        m
    };
    let mut m = held(false);
    for fine in [false, true] {
        assert_eq!(
            key(&mut m, LevelKey::Step { up: true, fine }),
            Turn::nothing()
        );
    }
    assert_eq!(m.grab(at(1), on(100)), Turn::nothing());
    assert_eq!(m.drag(at(2), on(100)), Turn::nothing());
    let away = Some(Touch { level: 90, off: 60 });
    assert_eq!(m.drag(at(3), away), Turn::nothing());
    assert_eq!(
        (m.hand.unwrap().level, keep(&mut m)),
        (130, Turn::nothing())
    );
    // From there it only goes down.
    let mut m = held(false);
    m.grab(at(1), on(100));
    assert_eq!(level_of(&m.drag(at(2), on(80))), 80);
    // What is muted sounds again, as loud as it can be asked for.
    let (to, muted) = (100, Some(false));
    assert_eq!(
        only(&key(&mut held(true), up())).want,
        Want::Level { to, muted }
    );
}

/// `audio.level.step`: 5%, and 1% with Shift, for every daemon.
#[test]
fn a_step_is_5_and_with_shift_1() {
    for whole in [true, false] {
        for (up, fine, to) in [
            (true, false, 65),
            (false, false, 55),
            (true, true, 61),
            (false, true, 59),
        ] {
            let mut m = panel_of(State { whole, ..room() });
            m.take(at(0));
            let want = only(&key(&mut m, LevelKey::Step { up, fine })).want.clone();
            match want {
                Want::Level { to: asked, .. } if whole => assert_eq!(asked, to),
                Want::Step(by) if !whole => assert_eq!(60 + by, i64::from(to)),
                other => panic!("{other:?}"),
            }
        }
    }
}

/// `audio.level.leap`: more than 30% louder in one move is heard only with Enter, or when
/// the hand lets go.
#[test]
fn a_leap_upwards_waits_for_enter() {
    let held = |level| {
        let mut m = panel_of(with(room(), "Box", |it| it.level = Some(level)));
        m.take(at(0));
        m
    };
    let nothing = Turn::nothing;
    // End.
    let mut m = held(10);
    let id = id_of(&m, "Box");
    assert_eq!(key(&mut m, LevelKey::Most), nothing());
    let hand = m.hand.unwrap();
    assert_eq!((hand.level, hand.typed, m.is_leap()), (10, Some(100), true));
    assert_eq!(give_back(&mut m), nothing(), "nothing was heard");
    m.take(at(0));
    key(&mut m, LevelKey::Most);
    let turn = keep(&mut m);
    assert_eq!((level_of(&turn), m.level(id)), (100, Some(100)));
    // Up to 30% is heard at once, and so is all that is quieter.
    assert_eq!(level_of(&key(&mut held(70), LevelKey::Most)), 100);
    assert_eq!(level_of(&key(&mut held(100), LevelKey::Least)), 0);
    // The hand on the waves: far away, back again, and slowly.
    let mut m = held(10);
    assert_eq!(m.grab(at(1), on(80)), nothing());
    assert!(m.is_leap() && m.is_pulled());
    assert_eq!(m.drag(at(2), on(10)), nothing());
    assert!(!m.is_leap());
    let slowly = m.drag(at(3), on(40));
    assert_eq!(level_of(&slowly), 40);
    // From what was asked last, whether that was answered or not.
    m.drag(at(4), on(70));
    assert_eq!((m.wait(id).unwrap().level, m.is_leap()), (70, false));
    m.drag(at(5), on(71));
    assert_eq!((m.wait(id).unwrap().level, m.is_leap()), (70, true));
    assert_eq!(level_of(&done(&mut m, 6, &slowly)), 70);
    let typed = m.hand.unwrap().typed;
    assert_eq!(typed, Some(71), "an answer sends nothing that waits");
    // The next move is not a large one any more.
    assert_eq!(m.drag(at(7), on(72)), nothing());
    assert_eq!((m.wait(id).unwrap().level, in_hand(&m)), (72, 72));
    // Back to where it was, on the same pull.
    let mut m = held(90);
    m.grab(at(1), on(90));
    m.drag(at(2), on(20));
    assert_eq!(m.drag(at(3), None), nothing());
    assert_eq!((m.hand.unwrap().typed, m.is_leap()), (Some(90), true));
}

/// `audio.level.leap`: what waited and was pulled back has changed nothing, not even a mute.
#[test]
fn a_leap_that_is_pulled_back_leaves_the_mute() {
    let quiet = |it: &mut Told| (it.level, it.muted) = (Some(10), Some(true));
    for back in [None, on(10)] {
        let mut m = panel_of(with(room(), "Box", quiet));
        m.take(at(0));
        m.grab(at(1), on(80));
        assert!(m.is_leap());
        assert_eq!(m.drag(at(2), back), Turn::nothing());
        assert_eq!((in_hand(&m), keep(&mut m)), (10, Turn::nothing()));
    }
}

/// `audio.level.leap`: a mute does not count. The first sound after it is counted from the
/// level that it keeps, and not from silence.
#[test]
fn the_first_sound_after_a_mute_is_counted_from_what_it_keeps() {
    let quiet = |it: &mut Told| (it.level, it.muted) = (Some(50), Some(true));
    let mut m = panel_of(with(room(), "Box", quiet));
    m.take(at(0));
    assert_eq!(key(&mut m, LevelKey::Most), Turn::nothing());
    for waits in [95, 90, 85] {
        assert_eq!(key(&mut m, down()), Turn::nothing());
        assert_eq!((m.hand.unwrap().typed, m.is_leap()), (Some(waits), true));
    }
    let sounds = Want::Level {
        to: 80,
        muted: Some(false),
    };
    assert_eq!(only(&key(&mut m, down())).want, sounds);
    // The same with the pointer: 80% is no jump, and 81% is one.
    for (level, wants) in [(80, Some(&sounds)), (81, None)] {
        let mut m = panel_of(with(room(), "Box", quiet));
        m.take(at(0));
        let turn = m.grab(at(1), on(level));
        assert_eq!(
            (turn.asks.first().map(|it| &it.want), m.is_leap()),
            (wants, wants.is_none())
        );
    }
}

/// `audio.level.leap`: what was asked and done, and is told quieter since, was changed by
/// somebody else. The 30% count from there.
#[test]
fn a_leap_is_counted_from_what_is_told_after_the_answer() {
    let to = |level| with(room(), "Box", |it| it.level = Some(level));
    let lowered = || {
        let mut m = panel_of(to(85));
        m.take(at(0));
        let turn = key(&mut m, down());
        done(&mut m, 1, &turn);
        tell(&mut m, 2, to(20));
        m
    };
    let mut m = lowered();
    assert_eq!(key(&mut m, up()), Turn::nothing());
    assert_eq!((m.hand.unwrap().typed, m.is_leap()), (Some(85), true));
    let mut m = lowered();
    assert_eq!(key(&mut m, LevelKey::Most).asks, vec![]);
    assert!(m.is_leap());
    let mut m = lowered();
    m.grab(at(3), on(70));
    assert!(m.is_leap());
    // Without the hand a step goes from there too: quieter is not louder than what is heard.
    for (wish, level) in [(Wish::Quieter, 15), (Wish::Louder, 25)] {
        let mut m = panel_of(to(45));
        let turn = m.wish(at(0), Wish::Quieter);
        done(&mut m, 1, &turn);
        tell(&mut m, 2, to(20));
        assert_eq!(level_of(&m.wish(at(3), wish)), level);
    }
    // Before the answer it may be older than what was asked.
    let mut m = panel_of(to(10));
    m.take(at(0));
    m.grab(at(1), on(10));
    let turn = m.drag(at(2), on(40));
    tell(&mut m, 3, to(15));
    m.drag(at(4), on(70));
    assert_eq!(level_of(&done(&mut m, 5, &turn)), 70);
}

/// `audio.level.leap`: a level in the hand that somebody else has made much quieter waits as
/// a jump does, counted from what is heard now.
#[test]
fn a_level_that_others_made_much_quieter_waits() {
    let to = |level| with(room(), "Box", |it| it.level = Some(level));
    // Set to 80% by the hand, which still has it, and then to something else by another key.
    // `shown`: a message has shown the 80%, or only the answer said so.
    let lowered = |shown: bool, level| {
        let mut m = panel_of(to(85));
        m.take(at(0));
        let turn = key(&mut m, down());
        done(&mut m, 1, &turn);
        if shown {
            tell(&mut m, 2, to(80));
        }
        assert_eq!(tell(&mut m, 3, to(level)), Turn::nothing());
        m
    };
    let state = |m: &Model| {
        let hand = m.hand.unwrap();
        (hand.level, hand.typed, m.is_leap())
    };
    for shown in [true, false] {
        // 30% louder is none: the hand stays where it is.
        assert_eq!(state(&lowered(shown, 50)), (80, None, false));
        let mut m = lowered(shown, 20);
        assert_eq!(state(&m), (20, Some(80), true), "shown: {shown}");
        // Enter sets it, as it says.
        assert_eq!(level_of(&keep(&mut m)), 80);
        // Escape leaves what the other key has set.
        let mut m = lowered(shown, 20);
        give_back(&mut m);
        let id = id_of(&m, "Box");
        assert_eq!(m.level(id), Some(20));
        // Step by step it is heard again once it is no jump any more.
        let mut m = lowered(shown, 20);
        for waits in [75, 70, 65, 60, 55] {
            assert_eq!(key(&mut m, down()), Turn::nothing());
            assert_eq!(state(&m), (20, Some(waits), true));
        }
        assert_eq!(level_of(&key(&mut m, down())), 50);
    }
    // What is heard goes on as it is told, while the jump waits. It may end by that.
    let mut m = lowered(true, 20);
    tell(&mut m, 4, to(45));
    assert_eq!(state(&m), (45, Some(80), true));
    tell(&mut m, 5, to(60));
    assert_eq!(state(&m), (60, Some(80), false));
    // It may go above 100%. That is heard, and not asked for: Enter sets what waits, and if the
    // digits of that are taken back, nothing.
    let above = || {
        let mut m = lowered(true, 20);
        assert_eq!(tell(&mut m, 4, to(101)), Turn::nothing());
        assert_eq!(state(&m), (101, Some(80), false));
        m
    };
    assert_eq!(level_of(&keep(&mut above())), 80);
    assert_eq!(give_back(&mut above()).asks, []);
    let mut m = above();
    for typed in [Some(8), None] {
        assert_eq!(key(&mut m, LevelKey::Back), Turn::nothing());
        assert_eq!(state(&m), (101, typed, false));
    }
    assert_eq!(keep(&mut m).asks, []);
    // A level that is on its way is not taken for what is heard.
    let mut m = panel_of(to(85));
    m.take(at(0));
    let turn = key(&mut m, down());
    tell(&mut m, 1, to(20));
    assert_eq!(state(&m), (80, None, false));
    done(&mut m, 2, &turn);
    tell(&mut m, 3, to(80));
    assert_eq!(state(&m), (80, None, false));
}

/// `audio.level.hold`: a level that somebody else sets ends the hold of the pointer. What it
/// held is gone, and nothing is asked for until it takes hold again.
#[test]
fn a_hold_ends_when_somebody_else_sets_the_level() {
    let to = |level| with(room(), "Box", |it| it.level = Some(level));
    let ends = |m: &mut Model, level: u32| {
        let turn = tell(m, 10, to(i64::from(level)));
        let name = text("Box");
        assert_eq!(turn.says, [Word::LevelElsewhere { name, level }]);
        assert_eq!((turn.asks, m.hand, m.waits.len()), (vec![], None, 0));
        assert_eq!(m.level(id_of(m, "Box")), Some(level));
        // The pointer is still down. It moves, near and far, and lets go.
        for touch in [on(20), on(50), on(100), None, on(0)] {
            assert_eq!(m.drag(at(11), touch), Turn::nothing());
        }
        assert_eq!(m.lets_go(at(12)), Turn::nothing());
        // Taken again, it is pulled from what is heard.
        m.take(at(13));
        assert_eq!(m.grab(at(14), on(level)), Turn::nothing());
        let next = if level > 50 { level - 10 } else { level + 10 };
        assert_eq!(level_of(&m.drag(at(15), on(next))), next);
    };
    let held = |level| {
        let mut m = panel_of(to(80));
        m.take(at(0));
        (m.grab(at(1), on(level)), m)
    };
    // It holds the bright wave and has not moved.
    for level in [20, 79, 81, 100] {
        ends(&mut held(80).1, level);
    }
    // It has pulled, and that was done.
    for level in [20, 80] {
        let (_, mut m) = held(80);
        let turn = m.drag(at(2), on(60));
        done(&mut m, 3, &turn);
        assert_eq!(tell(&mut m, 4, to(60)), Turn::nothing());
        ends(&mut m, level);
    }
    // What it asked for is on its way, and so is what it wants after that.
    let (turn, mut m) = held(60);
    m.drag(at(2), on(50));
    ends(&mut m, 20);
    // The answer comes to nobody, and nothing more is sent.
    let (first, mut m) = (turn, held(60).1);
    m.drag(at(2), on(50));
    tell(&mut m, 3, to(20));
    assert_eq!(done(&mut m, 4, &first), Turn::nothing());
    // What waits for the pointer to let go, or for a second click, is gone too.
    let quiet = || {
        let mut m = panel_of(to(20));
        m.take(at(0));
        m.grab(at(1), on(90));
        assert!(m.is_leap());
        m
    };
    ends(&mut quiet(), 30);
    let mut m = quiet();
    m.lets_go(at(2));
    m.grab(at(3), on(90));
    ends(&mut m, 30);
}

/// `audio.level.hold`: what the hold itself has asked for does not end it, however late it is
/// told, nor does anything else that is told.
#[test]
fn a_hold_goes_on_when_what_it_asked_for_is_told() {
    let to = |level| with(room(), "Box", |it| it.level = Some(level));
    let holds = |m: &mut Model, level| {
        assert_eq!(tell(m, 9, to(level)), Turn::nothing());
        assert!(m.is_pulled(), "{level}% ended it");
    };
    let mut m = panel_of(to(80));
    m.take(at(0));
    m.grab(at(1), on(80));
    // The same once more, and something about another thing.
    holds(&mut m, 80);
    let other = with(to(80), "Radio", |it| it.level = Some(30));
    assert_eq!(tell(&mut m, 2, other), Turn::nothing());
    assert!(m.is_pulled());
    // Slowly down, and each level is told only after the next one was asked for.
    let mut turn = m.drag(at(3), on(75));
    for level in [70, 65, 60] {
        assert_eq!(m.drag(at(4), on(level)), Turn::nothing());
        turn = done(&mut m, 5, &turn);
        assert_eq!(level_of(&turn), level);
        holds(&mut m, i64::from(level) + 5);
    }
    // A daemon that gets there by and by.
    holds(&mut m, 62);
    done(&mut m, 6, &turn);
    holds(&mut m, 60);
    assert_eq!(m.waits, vec![]);
    // From there on the levels before are somebody else's.
    tell(&mut m, 7, to(70));
    assert_eq!(m.hand, None);

    // What was asked for before the pointer took hold is not somebody else's either.
    let mut m = panel_of(to(80));
    m.take(at(0));
    let turn = key(&mut m, down());
    m.grab(at(1), on(75));
    done(&mut m, 2, &turn);
    holds(&mut m, 75);

    // Above 100% the last wave is the bright one, and it is held as it is.
    let mut m = panel_of(to(130));
    m.take(at(0));
    m.grab(at(1), on(100));
    holds(&mut m, 130);
}

/// `audio.level.muted`: a mute that somebody else sets takes the level out of the hand, and the
/// speaker stays muted until the hand takes it again.
#[test]
fn a_mute_from_elsewhere_takes_the_level_out_of_the_hand() {
    let to = |level, muted| {
        with(room(), "Box", |it| {
            (it.level, it.muted) = (Some(level), Some(muted));
        })
    };
    let ends = |m: &mut Model, level: i64| {
        let turn = tell(m, 10, to(level, true));
        assert_eq!(turn.says, [Word::MutedElsewhere(text("Box"))]);
        assert_eq!((turn.asks, m.hand, m.waits.len()), (vec![], None, 0));
        // Whatever the hand did next was meant for what it held.
        for touch in [on(20), on(50), None] {
            assert_eq!(m.drag(at(11), touch), Turn::nothing());
        }
        assert_eq!(key(m, up()), Turn::nothing());
        assert_eq!(m.lets_go(at(12)), Turn::nothing());
        assert_eq!(keep(m), Turn::nothing());
        assert_eq!(give_back(m), Turn::nothing());
        assert_eq!(m.muted(id_of(m, "Box")), Some(true));
        // Taken again, moving it ends the mute as it always does.
        m.take(at(900));
        assert_eq!(m.grab(at(901), on(level as u32)), Turn::nothing());
        let sounds = Want::Level {
            to: level as u32 - 10,
            muted: Some(false),
        };
        assert_eq!(only(&m.drag(at(902), on(level as u32 - 10))).want, sounds);
    };
    let taken = || {
        let mut m = panel_of(to(80, false));
        m.take(at(0));
        m
    };
    // The pointer holds the bright wave, or has pulled it, and that was done or not.
    let mut m = taken();
    m.grab(at(1), on(80));
    ends(&mut m, 80);
    let pulled = |answers: bool| {
        let mut m = taken();
        m.grab(at(1), on(80));
        let turn = m.drag(at(2), on(60));
        if answers {
            done(&mut m, 3, &turn);
            tell(&mut m, 4, to(60, false));
        }
        m
    };
    ends(&mut pulled(true), 60);
    ends(&mut pulled(false), 60);
    // Another level at the same time: it is said once, and that it is muted.
    ends(&mut pulled(true), 30);
    // The keys have moved it, or something waits for Enter or for a second click.
    let mut m = taken();
    let turn = key(&mut m, down());
    done(&mut m, 2, &turn);
    tell(&mut m, 3, to(75, false));
    ends(&mut m, 75);
    let mut m = taken();
    key(&mut m, LevelKey::Digit(4));
    ends(&mut m, 80);
    let mut m = panel_of(to(20, false));
    m.take(at(0));
    m.grab(at(1), on(90));
    m.lets_go(at(2));
    assert!(m.hand.unwrap().by == By::Click);
    ends(&mut m, 20);
}

/// `audio.level.muted`: only a mute that is new and from elsewhere does that.
#[test]
fn a_mute_of_its_own_leaves_the_level_in_the_hand() {
    let muted = |muted| with(room(), "Box", |it| it.muted = Some(muted));
    for pulls in [true, false] {
        // The switch, or Alt N, while the level is in the hand.
        let mut m = panel();
        m.take(at(0));
        let turn = if pulls {
            m.grab(at(1), on(60));
            m.drag(at(2), on(50))
        } else {
            m.level_key(at(2), down())
        };
        done(&mut m, 3, &turn);
        let level = level_of(&turn);
        let lower = |it: bool| with(muted(it), "Box", |it| it.level = Some(i64::from(level)));
        tell(&mut m, 4, lower(false));
        let turn = m.wish(at(5), Wish::Mute);
        assert_eq!(only(&turn).want, Want::Mute(true));
        done(&mut m, 6, &turn);
        let said = tell(&mut m, 7, lower(true)).says;
        assert!(
            matches!(said[..], [Word::Muted { muted: true, .. }]),
            "{said:?}"
        );
        assert!(m.is_held(id_of(&m, "Box")) && m.is_pulled() == pulls);
        // The same once more, and that it sounds again, are no new mute.
        tell(&mut m, 8, lower(true));
        tell(&mut m, 9, lower(false));
        assert!(m.is_held(id_of(&m, "Box")));
    }
    // It was muted when the hand took it.
    let mut m = panel_of(muted(true));
    m.take(at(0));
    m.grab(at(1), on(60));
    tell(
        &mut m,
        2,
        with(muted(true), "Radio", |it| it.muted = Some(true)),
    );
    assert!(m.is_pulled());
    // What Escape brings back was asked for here, and another hand may have the level by then.
    let turn = m.drag(at(3), on(50));
    done(&mut m, 4, &turn);
    tell(
        &mut m,
        5,
        with(muted(false), "Box", |it| it.level = Some(50)),
    );
    give_back(&mut m);
    m.take(at(6));
    m.grab(at(7), on(60));
    tell(&mut m, 8, muted(true));
    assert!(m.is_pulled());
    // That hand may even have moved it, which ends the mute again once it is done.
    for answered in [false, true] {
        let mut m = panel_of(muted(true));
        m.take(at(0));
        let turn = key(&mut m, down());
        done(&mut m, 1, &turn);
        tell(
            &mut m,
            2,
            with(muted(false), "Box", |it| it.level = Some(55)),
        );
        let back = give_back(&mut m);
        m.take(at(3));
        assert_eq!(key(&mut m, down()), Turn::nothing());
        if answered {
            done(&mut m, 4, &back);
        }
        assert_eq!(tell(&mut m, 5, muted(true)).says, []);
        assert!(m.hand.is_some(), "answered: {answered}");
    }
    // Only taken by the keys: nothing waits, and Enter asks for nothing.
    let mut m = panel();
    m.take(at(0));
    assert_eq!(tell(&mut m, 1, muted(true)), Turn::nothing());
    assert!(m.hand.is_some());
    assert_eq!(keep(&mut m), Turn::nothing());
    // Moving the level of a microphone never opens it. It is said that it was shut.
    let open = |open: bool| with(room(), "Desk", |it| it.muted = Some(!open));
    let mut m = panel_of(open(true));
    choose(&mut m, "Desk");
    m.take(at(0));
    m.grab(at(1), on(100));
    let turn = tell(&mut m, 2, open(false));
    assert_eq!(turn.says, [Word::ShutElsewhere(text("Desk"))]);
    assert!(m.is_pulled());
    assert!(matches!(
        only(&m.drag(at(3), on(90))).want,
        Want::Level {
            to: 90,
            muted: None
        }
    ));
}

/// `audio.level.click`: a click that is a jump waits for a second one or for Enter; a pull sets
/// it when it lets go.
#[test]
fn a_click_that_is_a_jump_waits() {
    let clicked = |moves: &[u32]| {
        let mut m = panel_of(with(room(), "Box", |it| it.level = Some(20)));
        m.take(at(0));
        m.grab(at(1), on(90));
        for level in moves {
            assert_eq!(m.drag(at(2), on(*level)), Turn::nothing());
        }
        let turn = m.lets_go(at(3));
        (m, turn)
    };
    let clicks = |m: &Model| m.hand.is_some_and(|it| it.by == By::Click);
    // The hand trembles a little.
    for (moves, level) in [(&[][..], 90), (&[91], 91), (&[92, 89], 89)] {
        let (mut m, turn) = clicked(moves);
        assert_eq!(turn, Turn::nothing());
        assert_eq!(m.hand.unwrap().typed, Some(level));
        assert!(m.is_leap() && clicks(&m) && !m.is_pulled());
        // The second click may be a little beside the first.
        m.grab(at(4), on(level - 2));
        assert_eq!(m.hand.unwrap().typed, Some(level));
        assert_eq!(level_of(&m.lets_go(at(5))), level);
        assert_eq!(m.hand, None);
        let (mut m, _) = clicked(moves);
        assert_eq!(level_of(&keep(&mut m)), level);
    }
    // Three percent, or away from the waves, and it is a pull, also when it comes back.
    for (moves, level) in [(&[87][..], 87), (&[95, 90], 90)] {
        let (m, turn) = clicked(moves);
        assert_eq!((level_of(&turn), m.hand), (level, None));
    }
    // A second click that is pulled sets where it lets go.
    let (mut m, _) = clicked(&[]);
    m.grab(at(4), on(90));
    m.drag(at(5), on(70));
    assert_eq!(level_of(&m.lets_go(at(6))), 70);
    // A key after the click: the next click is a first one.
    let (mut m, _) = clicked(&[]);
    key(&mut m, down());
    assert!(m.is_leap() && !clicks(&m));
    m.grab(at(4), on(85));
    assert_eq!(m.lets_go(at(5)), Turn::nothing());
    assert!(clicks(&m));
    // What was typed or waits for Enter is not clicked either.
    let mut m = panel_of(with(room(), "Box", |it| it.level = Some(20)));
    m.take(at(0));
    key(&mut m, LevelKey::Most);
    m.grab(at(1), on(100));
    assert_eq!(m.lets_go(at(2)), Turn::nothing());
    assert_eq!(m.hand.unwrap().typed, Some(100));
}

/// `audio.level.click`, `audio.level.leap`, `audio.level.typed`: letting go sets only what the
/// pointer has pulled. What a key has made of it meanwhile waits for Enter.
#[test]
fn letting_go_sets_nothing_that_a_key_has_made() {
    let digit = LevelKey::Digit;
    let held = |moves: &[u32]| {
        let mut m = panel_of(with(room(), "Box", |it| it.level = Some(20)));
        m.take(at(0));
        m.grab(at(1), on(90));
        for level in moves {
            m.drag(at(2), on(*level));
        }
        m
    };
    let keys: [&[LevelKey]; 5] = [
        &[up()],
        &[down()],
        &[LevelKey::Most],
        &[digit(9), digit(9)],
        &[digit(3)],
    ];
    // A click, one that trembles, a pull, and one that came back.
    for moves in [&[][..], &[91], &[70], &[70, 90]] {
        for keys in keys {
            let mut m = held(moves);
            for one in keys {
                assert_eq!(key(&mut m, *one), Turn::nothing());
            }
            let waits = m.hand.unwrap().typed.expect("it waits");
            assert_eq!(m.lets_go(at(3)), Turn::nothing());
            assert_eq!(m.hand.unwrap().typed, Some(waits));
            assert!(!m.is_pulled() && m.hand.unwrap().by == By::Key);
            assert_eq!(level_of(&keep(&mut m)), waits);
            // The pointer that moves on has it again: a pull sets it, and a click still waits.
            let mut m = held(moves);
            keys.iter().for_each(|one| drop(key(&mut m, *one)));
            m.drag(at(3), on(80));
            assert_eq!(level_of(&m.lets_go(at(4))), 80);
            let mut m = held(&[]);
            keys.iter().for_each(|one| drop(key(&mut m, *one)));
            m.drag(at(3), on(91));
            assert_eq!(m.lets_go(at(4)), Turn::nothing());
            assert!(m.is_leap() && m.hand.unwrap().by == By::Click);
        }
    }
    // What a key has made so quiet that it is no jump is heard at once, as ever.
    let mut m = held(&[]);
    assert_eq!(level_of(&key(&mut m, LevelKey::Least)), 0);
    assert_eq!(m.lets_go(at(3)).asks, []);
    // The hold ends without letting go: nothing is set, and it waits as it would then.
    for (moves, clicked) in [(&[][..], true), (&[70], false)] {
        let mut m = held(moves);
        m.ends_hold();
        assert!(m.is_leap() && !m.is_pulled() && (m.hand.unwrap().by == By::Click) == clicked);
        assert_eq!(level_of(&keep(&mut m)), if clicked { 90 } else { 70 });
    }
}

/// `audio.level.click`, `audio.level.leap`: the pointer that is pulled away while the level
/// cannot be changed has pulled nothing. The click is still a click, and letting go sets
/// nothing, wherever the pointer is by then.
#[test]
fn a_pull_that_is_refused_is_no_pull() {
    let quiet = |name: &str| with(room(), name, |it| it.level = Some(20));
    let busy = [
        ("Box", Wish::Mute),
        ("Buds", Wish::Mute),
        ("Buds", Wish::Use),
        ("Buds", Wish::Set(Setting::Calls, false)),
        ("Radio", Wish::Mute),
    ];
    for (name, wish) in busy {
        for reply in [Reply::Done, Reply::Refused] {
            for to in [on(25), on(70), None] {
                let case = format!("{name}, {wish:?}, {reply:?}, {to:?}");
                let mut m = panel_of(quiet(name));
                choose(&mut m, name);
                m.take(at(0));
                m.grab(at(1), on(90));
                let errand = m.wish(at(2), wish);
                let number = only(&errand).number;
                let turn = m.drag(at(3), to);
                assert_eq!(turn.asks, [], "{case}");
                let back = to.is_none().then_some(Turn::nothing());
                let busy = Some(&Word::Why(Why::Busy));
                assert!(back == Some(turn.clone()) || said(&turn) == busy, "{case}");
                m.hear(at(4), &answer(number, reply));
                tell(&mut m, 5, quiet(name));
                m.pass(at(20_000));
                assert_eq!(m.lets_go(at(20_001)).asks, [], "{case}");
            }
        }
    }
}

/// `audio.level.typed`, `audio.level.leap`: a pointer that moves and does not change the level
/// has not pulled it. What a key has made still waits for Enter.
#[test]
fn a_pointer_that_changes_nothing_has_not_pulled() {
    let digit = LevelKey::Digit;
    let cases: [(u32, &[u32], [u32; 2], u32); 4] = [
        (20, &[], [2, 1], 21),
        (20, &[], [2, 2], 22),
        (90, &[70], [7, 0], 70),
        (90, &[70, 90], [9, 0], 90),
    ];
    for (down, moves, digits, level) in cases {
        let mut m = panel_of(with(room(), "Box", |it| it.level = Some(20)));
        m.take(at(0));
        m.grab(at(1), on(down));
        for to in moves {
            m.drag(at(2), on(*to));
        }
        for one in digits {
            assert_eq!(key(&mut m, digit(one)), Turn::nothing());
        }
        for _ in 0..3 {
            assert_eq!(m.drag(at(3), on(level)), Turn::nothing());
        }
        assert_eq!(m.lets_go(at(4)), Turn::nothing(), "{level}%");
        assert_eq!(m.hand.unwrap().typed, Some(level));
        assert_eq!(level_of(&keep(&mut m)), level);
    }
}

/// `audio.level.leap`: something else has raised the level in the hand, and lowered it again.
/// Letting go asks for it once more only if that is no more than 30% louder than what is heard.
#[test]
fn a_level_that_others_raised_is_set_again_by_30_at_most() {
    for (raised, lowered, waits) in [
        (100, 70, false),
        (100, 69, true),
        (101, 71, false),
        (101, 70, false),
        (101, 69, true),
        (140, 70, false),
    ] {
        let to = |level| with(room(), "Box", |it| it.level = Some(level));
        let mut m = panel_of(to(85));
        m.take(at(0));
        let turn = key(&mut m, down());
        done(&mut m, 1, &turn);
        for level in [80, 20] {
            tell(&mut m, 2, to(level));
        }
        assert_eq!(m.hand.unwrap().typed, Some(80));
        tell(&mut m, 3, to(raised));
        for _ in 0..2 {
            key(&mut m, LevelKey::Back);
        }
        assert_eq!(m.hand.unwrap().typed, None);
        tell(&mut m, 4, to(lowered));
        let case = format!("{raised}% and then {lowered}%");
        assert_eq!(m.is_leap(), waits, "{case}");
        let mut all = m.grab(at(5), on(100)).asks;
        all.extend(m.lets_go(at(6)).asks);
        let asks: &[u32] = if waits { &[] } else { &[100] };
        let asked: Vec<_> = all.iter().map(|it| it.want.clone()).collect();
        let level = |to: &u32| Want::Level {
            to: *to,
            muted: None,
        };
        assert_eq!(asked, asks.iter().map(level).collect::<Vec<_>>(), "{case}");
    }
}

/// `audio.level.leap`: while one request is on its way the keys go on, by no more than 30%
/// from that. If somebody else makes it quiet before the answer, the rest is a jump from what is
/// heard, and is not sent by itself.
#[test]
fn what_waits_for_an_answer_is_no_jump_from_what_others_have_set() {
    let to = |level| with(room(), "Box", |it| it.level = Some(level));
    for held in [true, false] {
        let mut m = panel_of(to(50));
        if held {
            m.take(at(0));
        }
        let first = m.wish(at(1), Wish::Louder);
        assert_eq!(level_of(&first), 55);
        for _ in 0..6 {
            m.wish(at(2), Wish::Louder);
        }
        tell(&mut m, 3, to(55));
        tell(&mut m, 4, to(5));
        let turn = done(&mut m, 5, &first);
        assert_eq!(turn.asks, [], "held: {held}");
        assert!(m.hand.is_none_or(|it| it.typed.is_some()) && m.waits.is_empty());
        assert_eq!(m.pass(at(20_000)).asks, [], "held: {held}");
    }
    // Less than that is sent, and what Enter has set is meant, whatever is heard by then.
    let mut m = panel_of(to(50));
    let first = m.wish(at(1), Wish::Louder);
    m.wish(at(2), Wish::Louder);
    tell(&mut m, 3, to(55));
    tell(&mut m, 4, to(40));
    assert_eq!(level_of(&done(&mut m, 5, &first)), 60);
    let mut m = panel_of(to(50));
    m.take(at(0));
    let first = key(&mut m, up());
    key(&mut m, LevelKey::Most);
    assert_eq!(keep(&mut m), Turn::nothing());
    tell(&mut m, 3, to(55));
    tell(&mut m, 4, to(5));
    assert_eq!(level_of(&done(&mut m, 5, &first)), 100);
}

/// `audio.level.leap`: the steps that work from anywhere, while a jump waits. They change what
/// waits, and end the waiting for a second click. Nothing is asked for that is a jump.
#[test]
fn a_step_from_anywhere_changes_a_jump_and_sets_none() {
    for (wish, level) in [(Wish::Louder, 95), (Wish::Quieter, 85)] {
        for lets_go in [true, false] {
            let mut m = panel_of(with(room(), "Box", |it| it.level = Some(20)));
            m.take(at(0));
            m.grab(at(1), on(90));
            if lets_go {
                m.lets_go(at(2));
            }
            assert_eq!(m.wish(at(3), wish), Turn::nothing());
            assert_eq!(m.hand.unwrap().typed, Some(level));
            if lets_go {
                m.grab(at(4), on(level));
            }
            assert_eq!(m.lets_go(at(5)), Turn::nothing());
            assert!(m.is_leap());
            assert_eq!(level_of(&keep(&mut m)), level);
        }
    }
    // To the end of what is no jump any more: that is heard, and is 30% louder.
    let mut m = panel_of(with(room(), "Box", |it| it.level = Some(20)));
    m.take(at(0));
    m.grab(at(1), on(90));
    m.lets_go(at(2));
    for _ in 0..7 {
        assert_eq!(m.wish(at(3), Wish::Quieter), Turn::nothing());
    }
    assert_eq!(level_of(&m.wish(at(4), Wish::Quieter)), 50);
}

/// `audio.level.leap`: a key that is held does not run away from a slow daemon.
#[test]
fn steps_wait_for_the_daemon() {
    let start = with(room(), "Box", |it| it.level = Some(10));
    for whole in [true, false] {
        let mut m = panel_of(State {
            whole,
            ..start.clone()
        });
        let id = id_of(&m, "Box");
        let first = m.wish(at(1), Wish::Louder);
        for _ in 0..6 {
            assert_eq!(m.wish(at(2), Wish::Louder), Turn::nothing());
        }
        assert_eq!(m.level(id), Some(45));
        assert_eq!(refused(&mut m, 3, Wish::Louder), Why::Ahead);
        m.take(at(4));
        assert_eq!(said(&key(&mut m, up())), Some(&Word::Why(Why::Ahead)));
        done(&mut m, 5, &first);
        key(&mut m, up());
        assert_eq!(m.level(id), Some(50));
    }
}

/// `audio.level.typed`
#[test]
fn a_typed_level_waits_for_enter() {
    let mut m = panel();
    m.take(m.now);
    let typed = |m: &Model| m.hand.unwrap().typed;
    for (digit, shows) in [(4, 4), (2, 42), (7, 7), (0, 70)] {
        let turn = key(&mut m, LevelKey::Digit(digit));
        assert_eq!(turn, Turn::nothing());
        assert_eq!(typed(&m), Some(shows));
    }
    key(&mut m, LevelKey::Back);
    assert_eq!(typed(&m), Some(7));
    key(&mut m, LevelKey::Back);
    assert_eq!(typed(&m), None);
    for digit in [1, 0, 0] {
        key(&mut m, LevelKey::Digit(digit));
    }
    assert_eq!(level_of(&keep(&mut m)), 100);
    assert_eq!(m.hand, None);
}

/// `audio.level.typed`: if Enter cannot set what waits, that is said, and not only what
/// it would have to wait for.
#[test]
fn a_level_that_enter_cannot_set_is_said_to_be_dropped() {
    let quiet = |it: &mut Told| (it.level, it.muted) = (Some(20), Some(true));
    let mut m = panel_of(with(room(), "Box", quiet));
    m.take(at(0));
    key(&mut m, LevelKey::Most);
    m.wish(at(1), Wish::Mute);
    let turn = keep(&mut m);
    assert_eq!((turn.asks, m.hand), (vec![], None));
    assert_eq!(turn.says, vec![Word::LevelDropped(100, Why::Busy)]);
}

/// `audio.level.hand`
#[test]
fn what_is_told_does_not_move_the_hand() {
    let mut m = panel();
    let id = id_of(&m, "Box");
    m.take(m.now);
    let first = key(&mut m, down());
    assert_eq!((m.level(id), level_of(&first)), (Some(55), 55));
    // The answer to an earlier movement comes late.
    tell(&mut m, 5, with(room(), "Box", |it| it.level = Some(58)));
    assert_eq!(m.level(id), Some(55));
    assert_eq!(m.hand.unwrap().was, 60, "that was the hand itself");

    // Taken and not moved: the volume keys still have it.
    let mut m = panel();
    m.take(m.now);
    tell(&mut m, 5, with(room(), "Box", |it| it.level = Some(65)));
    let hand = m.hand.unwrap();
    assert_eq!((hand.level, hand.was), (65, 65));
}

/// `audio.level.back`
#[test]
fn escape_brings_back_what_was_there() {
    let muted = |state| with(state, "Box", |it| it.muted = Some(true));
    let mut m = panel_of(muted(room()));
    m.take(m.now);
    let turn = key(&mut m, down());
    assert_eq!(
        only(&turn).want,
        Want::Level {
            to: 55,
            muted: Some(false)
        }
    );
    done(&mut m, 10, &turn);
    tell(&mut m, 11, with(room(), "Box", |it| it.level = Some(55)));
    assert_eq!(m.waits, vec![]);
    let back = give_back(&mut m);
    assert_eq!(
        only(&back).want,
        Want::Level {
            to: 60,
            muted: Some(true)
        }
    );

    // Somebody else has turned it down meanwhile: that is what comes back.
    let mut m = panel();
    m.take(m.now);
    let turn = key(&mut m, up());
    assert_eq!(level_of(&turn), 65);
    done(&mut m, 5, &turn);
    tell(&mut m, 6, with(room(), "Box", |it| it.level = Some(65)));
    tell(&mut m, 7, with(room(), "Box", |it| it.level = Some(20)));
    assert_eq!(m.hand.unwrap().typed, Some(65), "the hand has it");
    assert_eq!(give_back(&mut m), Turn::nothing(), "it is there already");
    assert_eq!(m.level(id_of(&m, "Box")), Some(20));

    // Nothing was moved: nothing is asked for.
    let mut m = panel();
    m.take(m.now);
    assert_eq!(give_back(&mut m), Turn::nothing());
    m.take(m.now);
    key(&mut m, LevelKey::Digit(9));
    assert_eq!(give_back(&mut m), Turn::nothing());
}

/// `audio.level.one`
#[test]
fn only_the_last_level_is_sent_after_an_answer() {
    let mut m = panel();
    m.take(m.now);
    let first = key(&mut m, down());
    for _ in 0..4 {
        assert_eq!(key(&mut m, down()), Turn::nothing(), "one is on its way");
    }
    let next = done(&mut m, 20, &first);
    assert_eq!(level_of(&next), 35);
    let last = done(&mut m, 40, &next);
    assert_eq!(last, Turn::nothing());
    let turn = tell(&mut m, 45, with(room(), "Box", |it| it.level = Some(35)));
    assert_eq!((turn, m.waits.len()), (Turn::nothing(), 0));
    // Letting go says how loud it is.
    let turn = keep(&mut m);
    assert!(matches!(said(&turn), Some(Word::LevelIs { level: 35, .. })));
    assert_eq!(turn.asks, vec![]);
}

/// `audio.level.other`
#[test]
fn the_hand_lets_go_when_its_thing_goes() {
    let mut m = panel();
    choose(&mut m, "Screen");
    m.take(m.now);
    key(&mut m, up());
    tell(&mut m, 5, without(room(), &["Screen"]));
    assert_eq!((m.hand, m.waits.len()), (None, 0));

    // Call quality has a level of its own.
    let mut m = panel();
    choose(&mut m, "Buds");
    m.take(m.now);
    tell(&mut m, 5, with(room(), "Buds", |it| it.call = true));
    assert_eq!(m.hand, None);

    // Another row: what was there before comes back.
    let mut m = panel();
    m.take(m.now);
    let sent = key(&mut m, up());
    done(&mut m, 2, &sent);
    let id = id_of(&m, "Screen");
    let turn = m.choose(at(3), id);
    assert_eq!((level_of(&turn), m.hand), (60, None));
}

/// `fan.hand.keeps`
#[test]
fn taking_hold_beside_the_level_does_not_move_it() {
    let mut m = panel();
    m.take(m.now);
    let turn = m.grab(at(1), on(62));
    assert!(m.is_pulled());
    assert_eq!((m.hand.unwrap().level, turn), (60, Turn::nothing()));
    // It moves with the hand from there on.
    let turn = m.drag(at(2), on(72));
    assert_eq!(level_of(&turn), 70);
    // Pulled away, it is what it was; and back.
    let far = Some(Touch { level: 90, off: 60 });
    m.drag(at(3), far);
    assert_eq!(m.hand.unwrap().level, 60);
    m.drag(at(4), on(82));
    assert_eq!(m.hand.unwrap().level, 80);

    // Not even a mute ends by that.
    let mut m = panel_of(with(room(), "Box", |it| it.muted = Some(true)));
    m.take(at(0));
    assert_eq!(m.grab(at(1), on(60)), Turn::nothing());

    // Far from the level the hand takes it at once; beside every wave it holds nothing.
    let mut m = panel();
    m.take(m.now);
    let beside = Some(Touch { level: 20, off: 12 });
    assert_eq!(m.grab(at(1), beside), Turn::nothing());
    assert!(!m.is_pulled());
    assert_eq!(m.drag(at(2), on(20)), Turn::nothing());
    let turn = m.grab(at(3), on(20));
    assert!(m.is_pulled());
    assert_eq!(level_of(&turn), 20);
}

/// The level in the hand, whether it is asked for or waits.
fn in_hand(m: &Model) -> u32 {
    let hand = m.hand.unwrap();
    hand.typed.unwrap_or(hand.level)
}

/// `fan.hand.reaches`
#[test]
fn a_pull_reaches_both_ends() {
    let held = |from| {
        let mut m = panel();
        m.take(at(0));
        assert_eq!(m.grab(at(0), on(from)), Turn::nothing());
        m
    };
    for from in [58, 59, 60, 61, 62] {
        let mut m = held(from);
        let mut last = 60;
        for to in from..=100 {
            m.drag(at(0), on(to));
            let level = in_hand(&m);
            assert!(
                (last..=last + 2).contains(&level),
                "from {from} at {to}: {level}"
            );
            last = level;
        }
        assert_eq!(last, 100, "from {from}");
        for to in (0..=from).rev() {
            m.drag(at(0), on(to));
        }
        assert_eq!(in_hand(&m), 0, "from {from}");
    }
    // A press on the wave beside the bright one is meant for that, and one on the last wave
    // for 100%.
    for (from, to) in [(60, 65), (60, 55), (98, 100), (2, 0)] {
        let mut m = panel_of(with(room(), "Box", |it| it.level = Some(from)));
        m.take(at(0));
        assert_eq!(level_of(&m.grab(at(0), on(to))), to);
    }
}

// ---- Mute ----

/// `audio.mute.apart`
#[test]
fn muted_is_not_0_percent() {
    let mut m = panel();
    let turn = m.wish(at(1), Wish::Mute);
    assert_eq!(only(&turn).want, Want::Mute(true));
    done(&mut m, 2, &turn);
    let turn = tell(&mut m, 3, with(room(), "Box", |it| it.muted = Some(true)));
    assert!(matches!(
        said(&turn),
        Some(Word::Muted {
            muted: true,
            level: Some(60),
            ..
        })
    ));
    assert_eq!(m.end(m.this().unwrap()), End::Muted);
    assert_eq!(m.level(id_of(&m, "Box")), Some(60), "it keeps its level");

    let m = panel_of(with(room(), "Box", |it| it.level = Some(0)));
    assert_eq!(m.end(m.this().unwrap()), End::Level(Some(0)));
    assert_eq!(m.muted(id_of(&m, "Box")), Some(false));
}

/// `audio.mute.moves`
#[test]
fn a_moved_level_sounds_but_opens_no_microphone() {
    let mut m = panel_of(with(room(), "Radio", |it| it.muted = Some(true)));
    choose(&mut m, "Radio");
    let turn = m.wish(at(1), Wish::Louder);
    assert_eq!(
        only(&turn).want,
        Want::Level {
            to: 100,
            muted: Some(false)
        },
        "it is loud enough, but muted"
    );
    let mut m = panel();
    choose(&mut m, "Desk");
    let turn = m.wish(at(1), Wish::Quieter);
    assert_eq!(
        only(&turn).want,
        Want::Level {
            to: 95,
            muted: None
        }
    );
    assert_eq!(refused(&mut m, 2, Wish::Mute), Why::IsMicrophone);
}

// ---- Microphones ----

/// `audio.mic.known`
#[test]
fn a_microphone_is_not_called_shut_without_knowing() {
    let m = panel();
    assert_eq!(m.gate(id_of(&m, "Desk")), Gate::Shut);
    assert_eq!(m.is_open(), Some(false));
    let m = panel_of(with(room(), "Buds ear", |it| it.muted = None));
    assert_eq!(m.is_open(), None, "one that is not in use counts too");

    // Shutting that is not confirmed.
    let open = || with(room(), "Desk", |it| it.muted = Some(false));
    let mut m = panel_of(open());
    let id = id_of(&m, "Desk");
    let turn = m.wish(at(1), Wish::Gate);
    let turn = m.hear(at(2), &answer(only(&turn).number, Reply::Unknown));
    assert!(matches!(said(&turn), Some(Word::GateUnsure(_, false))));
    assert_eq!((m.gate(id), m.is_open()), (Gate::Unsure, None));
    assert_eq!(m.bottom(), Bottom::UnsureGate(id));
    // The same told again is no confirmation; that it is shut is one.
    tell(&mut m, 3, open());
    assert_eq!(m.gate(id), Gate::Unsure);
    tell(&mut m, 4, room());
    assert_eq!((m.gate(id), m.is_open()), (Gate::Shut, Some(false)));

    // One that is shut while it was being opened is not shut before the answer.
    let mut m = panel();
    m.wish(at(1), Wish::Gate);
    let shuts = m.wish(at(2), Wish::Gate);
    assert_eq!(only(&shuts).want, Want::Shut);
    tell(&mut m, 3, room());
    assert!(m.turning.is_some());
    done(&mut m, 4, &shuts);
    assert!(m.turning.is_none());
}

/// `audio.mic.known`, `audio.ask.truth`: that the daemon has done it is not yet that it is
/// so.
#[test]
fn an_answer_alone_does_not_make_a_microphone_shut() {
    let mut m = panel();
    let id = id_of(&m, "Desk");
    let open = m.wish(at(10), Wish::Gate);
    m.hear(at(20), &answer(only(&open).number, Reply::Unknown));
    // It is told as shut, but that is older than the opening.
    let shut = m.wish(at(30), Wish::Gate);
    let turn = done(&mut m, 40, &shut);
    assert_eq!((turn.says, m.gate(id)), (vec![], Gate::Unsure));
    let turn = m.clone().pass(at(40 + SHOW_MS));
    assert!(matches!(said(&turn), Some(Word::GateUnsure(_, false))));
    let turn = tell(&mut m, 50, room());
    assert_eq!(said(&turn), Some(&Word::Shut(text("Desk"), 0)));
    assert_eq!(m.gate(id), Gate::Shut);

    // Nor is it enough if all is told by a reading from before the opening.
    let mut m = panel();
    let read = m.wish(at(1), Wish::Read);
    m.wish(at(2), Wish::Gate);
    let shut = m.wish(at(3), Wish::Gate);
    done(&mut m, 4, &shut);
    let turn = tell(&mut m, 5, room());
    assert_eq!((turn.says, m.gate(id)), (vec![], Gate::Unsure));
    done(&mut m, 5, &read);
    let turn = tell(&mut m, 6, room());
    assert_eq!(said(&turn), Some(&Word::Shut(text("Desk"), 0)));
}

/// `audio.ask.doubt`: that the daemon does not know for a moment how a microphone stands
/// is no news of what was asked.
#[test]
fn a_microphone_that_is_told_again_stays_in_doubt() {
    let mut m = panel();
    let id = id_of(&m, "Desk");
    let open = m.wish(at(1), Wish::Gate);
    m.hear(at(2), &answer(only(&open).number, Reply::Unknown));
    tell(&mut m, 3, with(room(), "Desk", |it| it.muted = None));
    tell(&mut m, 4, room());
    assert_eq!((m.gate(id), m.is_open()), (Gate::Unsure, None));
    // The same for one that was to be shut. That it is told as shut is no news either.
    let open = || with(room(), "Desk", |it| it.muted = Some(false));
    let mut m = panel_of(open());
    let shut = m.wish(at(1), Wish::Gate);
    m.hear(at(2), &answer(only(&shut).number, Reply::Unknown));
    tell(&mut m, 3, with(room(), "Desk", |it| it.muted = None));
    tell(&mut m, 4, room());
    assert_eq!((m.gate(id), m.is_open()), (Gate::Unsure, None));
}

/// `audio.ask.doubt`: what the daemon tells first after it was gone may have been read
/// before it came to what was asked.
#[test]
fn an_opening_stays_in_doubt_when_the_daemon_comes_back() {
    let gone = |state: State, back: u64| {
        let mut m = panel_of(state);
        m.wish(at(1), Wish::Gate);
        m.hear(at(2), &News::Down);
        tell(&mut m, back, room());
        m
    };
    for back in [3, 3 + LOST_MS] {
        let mut m = gone(room(), back);
        let id = id_of(&m, "Desk");
        assert_eq!((m.gate(id), m.is_open()), (Gate::Unsure, None));
        let read = m.wish(at(2000), Wish::Check);
        tell(&mut m, 2001, room());
        done(&mut m, 2002, &read);
        assert_eq!(m.gate(id), Gate::Shut);
    }
    // One that was to be shut can only be shut by that.
    let open = with(room(), "Desk", |it| it.muted = Some(false));
    let m = gone(open, 3);
    assert_eq!(m.gate(id_of(&m, "Desk")), Gate::Shut);
}

/// `audio.mic.known`: two answers to one request that say the opposite prove nothing.
#[test]
fn a_refusal_after_it_was_done_does_not_make_a_microphone_shut() {
    let mut m = panel();
    let id = id_of(&m, "Desk");
    let open = m.wish(at(10), Wish::Gate);
    done(&mut m, 20, &open);
    let turn = m.hear(at(30), &answer(only(&open).number, Reply::Refused));
    assert_eq!((m.gate(id), m.is_open()), (Gate::Unsure, None));
    assert_eq!(said(&turn), Some(&Word::GateUnsure(text("Desk"), true)));
    // Nor when it was shut.
    let open = with(room(), "Desk", |it| it.muted = Some(false));
    let mut m = panel_of(open);
    let shut = m.wish(at(10), Wish::Gate);
    done(&mut m, 20, &shut);
    let turn = m.hear(at(30), &answer(only(&shut).number, Reply::Refused));
    assert_eq!(said(&turn), Some(&Word::GateUnsure(text("Desk"), false)));
    assert_ne!(m.gate(id_of(&m, "Desk")), Gate::Shut);
}

/// `audio.mic.known`: from the request on it may be open.
#[test]
fn a_microphone_that_is_being_opened_is_not_called_shut() {
    let mut m = panel();
    let id = id_of(&m, "Desk");
    let open = m.wish(at(1), Wish::Gate);
    assert_eq!((m.gate(id), m.is_open()), (Gate::Unsure, None));
    assert_eq!(m.gate(id_of(&m, "Buds ear")), Gate::Shut);
    done(&mut m, 2, &open);
    assert_eq!((m.gate(id), m.is_open()), (Gate::Unsure, None));
    tell(&mut m, 3, with(room(), "Desk", |it| it.muted = Some(false)));
    assert_eq!((m.gate(id), m.is_open()), (Gate::Open, Some(true)));
    // If it is refused, it is as it was.
    let mut m = panel();
    let open = m.wish(at(1), Wish::Gate);
    m.hear(at(2), &answer(only(&open).number, Reply::Refused));
    assert_eq!((m.gate(id), m.is_open()), (Gate::Shut, Some(false)));
}

/// `audio.mic.known`: what is said of the level of a microphone does not call it shut while
/// nobody knows.
#[test]
fn a_level_does_not_say_that_a_microphone_in_doubt_is_shut() {
    let quieter = |m: &mut Model, ms| {
        choose(m, "Desk");
        let turn = m.wish(at(ms), Wish::Quieter);
        assert_eq!(done(m, ms, &turn).says, vec![]);
    };
    let gate = |turn: &Turn| match said(turn) {
        Some(Word::LevelIs { gate, .. }) => *gate,
        other => panic!("no level: {other:?}"),
    };
    let to = |level| with(room(), "Desk", |it| it.level = Some(level));
    let mut m = panel();
    quieter(&mut m, 1);
    assert_eq!(gate(&tell(&mut m, 1, to(95))), Some(Gate::Shut));
    let open = m.wish(at(2), Wish::Gate);
    m.hear(at(3), &answer(only(&open).number, Reply::Unknown));
    quieter(&mut m, 4);
    assert_eq!(gate(&tell(&mut m, 5, to(90))), Some(Gate::Unsure));
    // Nor when it holds already as the hand lets go.
    m.take(at(6));
    let turn = key(&mut m, down());
    done(&mut m, 6, &turn);
    tell(&mut m, 7, to(85));
    assert_eq!(gate(&keep(&mut m)), Some(Gate::Unsure));
    // The reading that ends the one doubt ends the other too, and is said of both.
    m.wish(at(8), Wish::Quieter);
    m.pass(at(8 + ANSWER_MS));
    let read = m.wish(at(6000), Wish::Check);
    tell(&mut m, 6001, to(85));
    let turn = done(&mut m, 6002, &read);
    let shut = |it: &Word| matches!(it, Word::LevelIs { gate, .. } if *gate == Some(Gate::Shut));
    assert!(turn.says.iter().any(shut), "{:?}", turn.says);
    assert_eq!(said(&turn), Some(&Word::GateIs(text("Desk"), false)));
}

/// `audio.ask.doubt`: a new doubt takes nothing from an older one.
#[test]
fn every_doubt_stays_until_it_is_ended() {
    let hears = |m: &mut Model, ms, turn: &Turn, reply| {
        m.hear(at(ms), &answer(only(turn).number, reply));
    };
    // Shutting follows an opening that nobody has answered yet, and is refused.
    let mut m = panel();
    let id = id_of(&m, "Desk");
    let open = m.wish(at(1), Wish::Gate);
    let shut = m.wish(at(2), Wish::Gate);
    hears(&mut m, 3, &open, Reply::Unknown);
    hears(&mut m, 4, &shut, Reply::Refused);
    assert_eq!((m.gate(id), m.is_open()), (Gate::Unsure, None));

    // Another microphone is opened elsewhere, and shutting both is not confirmed.
    let ear = id_of(&m, "Buds ear");
    let both = with(room(), "Buds ear", |it| it.muted = Some(false));
    tell(&mut m, 5, both);
    let shut = m.wish(at(6), Wish::Gate);
    hears(&mut m, 7, &shut, Reply::Unknown);
    assert_eq!((m.gate(id), m.gate(ear)), (Gate::Unsure, Gate::Unsure));
    tell(&mut m, 8, room());
    assert_eq!((m.gate(id), m.gate(ear)), (Gate::Unsure, Gate::Shut));

    // Two levels.
    let mut m = panel();
    for name in ["Box", "Radio"] {
        choose(&mut m, name);
        let turn = m.wish(at(1), Wish::Quieter);
        hears(&mut m, 2, &turn, Reply::Unknown);
    }
    for name in ["Box", "Radio"] {
        assert!(m.is_level_unsure(id_of(&m, name)), "{name}");
    }
}

/// `audio.mic.shut`
#[test]
fn every_microphone_can_be_shut_at_any_time() {
    let mut open = with(room(), "Desk", |it| it.muted = Some(false));
    open = with(open, "Buds ear", |it| it.muted = Some(false));
    let mut m = panel_of(open.clone());
    // Something else is under way, and something has just changed.
    choose(&mut m, "Screen");
    m.wish(at(1), Wish::Use);
    open.output = Some(text("key Buds"));
    tell(&mut m, 2, open);
    let turn = m.wish(at(3), Wish::Gate);
    assert_eq!(only(&turn).want, Want::Shut);
    assert!(only(&turn).key.is_empty(), "it is about all of them");
    done(&mut m, 4, &turn);
    let turn = tell(&mut m, 5, room());
    assert!(matches!(said(&turn), Some(Word::Shut(_, 2))));
}

/// `audio.mic.shut`: also if none of the microphones is kept, because its key is too long.
#[test]
fn a_microphone_without_a_row_can_be_shut() {
    let only_one = |muted| {
        let mut one = microphone("Desk");
        (one.key, one.muted) = (text(&"k".repeat(LONGEST_KEY + 1)), Some(muted));
        let mut state = state(vec![output("Box"), one.clone()], "Box", "");
        state.microphone = Some(one.key);
        state
    };
    let begun = || {
        let mut m = panel_of(only_one(false));
        assert_eq!((m.is_open(), m.why(Wish::Gate)), (Some(true), None));
        let shut = m.wish(at(1), Wish::Gate);
        assert_eq!(only(&shut).want, Want::Shut);
        (m, shut)
    };
    let nobody = Vec::new;
    let (mut m, shut) = begun();
    assert_eq!(refused(&mut m, 2, Wish::Gate), Why::Shutting);
    tell(&mut m, 3, only_one(true));
    let turn = done(&mut m, 4, &shut);
    assert_eq!(said(&turn), Some(&Word::Shut(nobody(), 1)));
    assert_eq!((m.is_open(), m.turning), (Some(false), None));
    // It is followed to its end, whatever that is.
    let (mut m, _) = begun();
    let turn = m.pass(at(1 + ANSWER_MS));
    assert_eq!(said(&turn), Some(&Word::GateUnsure(nobody(), false)));
    assert_eq!((m.is_open(), m.unsure_gates.len()), (Some(true), 0));
    let (mut m, shut) = begun();
    let turn = m.hear(at(2), &answer(only(&shut).number, Reply::Refused));
    assert_eq!(said(&turn), Some(&Word::GateRefused(nobody(), false)));
    // It goes meanwhile.
    let (mut m, shut) = begun();
    tell(&mut m, 2, state(vec![output("Box")], "Box", ""));
    assert_eq!((done(&mut m, 3, &shut).says, m.turning), (vec![], None));
}

/// `audio.mic.named`
#[test]
fn what_is_said_of_shutting_is_about_what_is_here() {
    let both = || {
        let state = with(room(), "Desk", |it| it.muted = Some(false));
        with(state, "Buds ear", |it| it.muted = None)
    };
    let begun = || {
        let mut m = panel_of(both());
        let shut = m.wish(at(1), Wish::Gate);
        tell(&mut m, 2, without(both(), &["Desk"]));
        (m, shut)
    };
    let ear = || text("Buds ear");
    let (mut m, shut) = begun();
    tell(&mut m, 3, without(room(), &["Desk"]));
    let turn = done(&mut m, 4, &shut);
    assert_eq!(said(&turn), Some(&Word::Shut(ear(), 0)));
    let (mut m, shut) = begun();
    let turn = m.hear(at(3), &answer(only(&shut).number, Reply::Unknown));
    assert_eq!(said(&turn), Some(&Word::GateUnsure(ear(), false)));
    assert_eq!(m.gate(id_of(&m, "Buds ear")), Gate::Unsure);
    // The other one is shut already when this one goes.
    let mut m = panel_of(with(room(), "Desk", |it| it.muted = Some(false)));
    let shut = m.wish(at(1), Wish::Gate);
    tell(&mut m, 2, without(room(), &["Desk"]));
    let turn = done(&mut m, 3, &shut);
    assert_eq!(said(&turn), Some(&Word::Shut(ear(), 0)));
    // One of two that were open.
    let open = with(both(), "Buds ear", |it| it.muted = Some(false));
    let mut m = panel_of(open.clone());
    let shut = m.wish(at(1), Wish::Gate);
    tell(&mut m, 2, without(open, &["Desk"]));
    tell(&mut m, 3, without(room(), &["Desk"]));
    let turn = done(&mut m, 4, &shut);
    assert_eq!(said(&turn), Some(&Word::Shut(ear(), 1)));
    // None is left.
    let mut m = panel_of(both());
    let shut = m.wish(at(1), Wish::Gate);
    tell(&mut m, 2, without(both(), &["Desk", "Buds ear", "Buds"]));
    assert_eq!((done(&mut m, 3, &shut).says, m.turning), (vec![], None));
}

/// `audio.mic.open`
#[test]
fn only_the_switch_opens_a_microphone() {
    let mut m = panel();
    let turn = m.wish(at(1), Wish::Gate);
    let ask = only(&turn);
    assert_eq!(
        (&ask.want, string(&ask.key)),
        (&Want::Open, "key Desk".into())
    );
    done(&mut m, 2, &turn);
    let mut open = with(room(), "Desk", |it| it.muted = Some(false));
    open.things.push(listener("Talk", "Desk"));
    let turn = tell(&mut m, 3, open);
    assert!(matches!(said(&turn), Some(Word::Opened(_, 1))));

    // It is another one by now: nothing is said to be open, and nothing is said at all
    // before the answer.
    let (mut m, open) = overtaken(true);
    assert!(m.turning.is_some());
    let turn = m.hear(at(3), &answer(only(&open).number, Reply::Refused));
    assert_eq!(turn.says, vec![Word::NothingOpened]);
    assert_eq!(m.is_open(), Some(false));
}

/// A microphone was to be opened, and before the answer another one is in use.
fn overtaken(whole: bool) -> (Model, Turn) {
    let mut state = room();
    state.whole = whole;
    let mut m = panel_of(state.clone());
    let open = m.wish(at(1), Wish::Gate);
    state.microphone = Some(text("key Buds ear"));
    let turn = tell(&mut m, 2, state);
    assert_eq!(turn.says, vec![]);
    (m, open)
}

/// `audio.mic.known`: today's daemon opens whichever microphone is in use when it comes to
/// the request, and a request without an answer can still come at any moment.
#[test]
fn an_opening_may_hit_the_microphone_that_is_in_use_by_then() {
    let gates = |m: &Model| ["Desk", "Buds ear"].map(|name| m.gate(id_of(m, name)));
    let both = [Gate::Unsure, Gate::Unsure];
    // One that is whole opens the one it was asked for, or none.
    let (m, _) = overtaken(true);
    assert_eq!(gates(&m), [Gate::Unsure, Gate::Shut]);
    let (m, open) = overtaken(false);
    assert_eq!(gates(&m), both);
    let hears = |reply| {
        let mut m = m.clone();
        m.hear(at(3), &answer(only(&open).number, reply));
        m
    };
    assert_eq!(gates(&hears(Reply::Refused)), [Gate::Shut; 2]);
    assert_eq!(gates(&hears(Reply::Unknown)), both);
    // It was done, but to which of them is seen only when one is told as open.
    let mut m = hears(Reply::Done);
    assert_eq!(gates(&m), both);
    let mut state = with(room(), "Buds ear", |it| it.muted = Some(false));
    (state.whole, state.microphone) = (false, Some(text("key Buds ear")));
    tell(&mut m, 4, state);
    assert_eq!(gates(&m), [Gate::Unsure, Gate::Open]);

    // The other one is in use only after the panel has given up.
    for (whole, other) in [(true, Gate::Shut), (false, Gate::Unsure)] {
        let mut state = State { whole, ..room() };
        let mut m = panel_of(state.clone());
        m.wish(at(1), Wish::Gate);
        m.pass(at(1 + ANSWER_MS));
        state.microphone = Some(text("key Buds ear"));
        tell(&mut m, 6000, state);
        assert_eq!(gates(&m), [Gate::Unsure, other]);
    }

    // The answer comes after the panel has given up.
    for reply in [Reply::Refused, Reply::Done] {
        let mut m = panel();
        let open = m.wish(at(1), Wish::Gate);
        m.pass(at(1 + ANSWER_MS));
        assert_eq!(gates(&m)[0], Gate::Unsure);
        m.hear(at(6000), &answer(only(&open).number, reply));
        let left = if reply == Reply::Done {
            Gate::Unsure
        } else {
            Gate::Shut
        };
        assert_eq!(gates(&m)[0], left);
    }
    // Somebody else opens it and shuts it again, and only then the request comes.
    let mut m = panel();
    m.wish(at(1), Wish::Gate);
    tell(&mut m, 2, with(room(), "Desk", |it| it.muted = Some(false)));
    assert_eq!(gates(&m)[0], Gate::Open);
    tell(&mut m, 3, room());
    assert_eq!(gates(&m)[0], Gate::Unsure);
}

/// `audio.mic.known`: the microphone goes while it is being opened.
#[test]
fn an_opening_waits_for_a_microphone_that_went() {
    let gone = || without(room(), &["Desk"]);
    let mut m = panel();
    m.wish(at(1), Wish::Gate);
    let turn = tell(&mut m, 2, gone());
    let unsure = Word::GateUnsure(text("Desk"), true);
    assert_eq!((turn.says, m.turning), (vec![unsure.clone()], None));
    assert_eq!(m.is_open(), Some(false));
    tell(&mut m, 3, room());
    assert_eq!(m.gate(id_of(&m, "Desk")), Gate::Unsure);

    // The same if it goes only after the panel has given up.
    let mut m = panel();
    m.wish(at(1), Wish::Gate);
    m.pass(at(1 + ANSWER_MS));
    tell(&mut m, 6000, gone());
    tell(&mut m, 6001, room());
    assert_eq!(m.gate(id_of(&m, "Desk")), Gate::Unsure);
    // Before the answer nobody knows that nothing was opened, whatever is told.
    let mut m = panel();
    m.wish(at(1), Wish::Gate);
    let mut none = room();
    none.microphone = None;
    assert_eq!(tell(&mut m, 2, none).says, vec![]);
    let mut other = gone();
    other.microphone = Some(text("key Buds ear"));
    let turn = tell(&mut m, 3, other);
    assert_eq!((turn.says, m.adrift.len()), (vec![unsure], 1));

    // Two of them, one after the other, and the first one is in use again.
    let mut m = panel();
    m.wish(at(1), Wish::Gate);
    tell(
        &mut m,
        2,
        State {
            microphone: Some(text("key Buds ear")),
            ..gone()
        },
    );
    // Before that a key does nothing: another one is in use by now.
    let ms = 2 + GUARD_MS;
    let second = m.wish(at(ms), Wish::Gate);
    assert_eq!(string(&only(&second).key), "key Buds ear");
    tell(&mut m, ms, without(gone(), &["Buds", "Buds ear"]));
    assert_eq!(m.adrift.len(), 2);
    tell(&mut m, ms, room());
    assert_eq!(m.gate(id_of(&m, "Desk")), Gate::Unsure);

    // Today's daemon opens the one that is in use instead.
    let mut m = panel_of(State {
        whole: false,
        ..room()
    });
    m.wish(at(1), Wish::Gate);
    let mut state = State {
        whole: false,
        ..gone()
    };
    state.microphone = Some(text("key Buds ear"));
    let turn = tell(&mut m, 2, state);
    let word = Word::GateUnsure(text("Buds ear"), true);
    assert_eq!((said(&turn), m.is_open()), (Some(&word), None));
}

/// `audio.mic.again`
#[test]
fn a_second_press_does_not_open_what_was_just_shut() {
    let open = with(room(), "Desk", |it| it.muted = Some(false));
    let mut m = panel_of(open);
    // A key on the headset was a moment faster.
    let turn = tell(&mut m, 1000, room());
    assert!(matches!(said(&turn), Some(Word::ShutElsewhere(_))));
    assert_eq!(refused(&mut m, 1300, Wish::Gate), Why::ShutJustNow);
    let turn = m.wish(at(1400), Wish::Gate);
    assert_eq!(only(&turn).want, Want::Open);
}

// ---- The list ----

/// `audio.list.here`
#[test]
fn what_is_not_connected_has_no_row() {
    let mut m = panel();
    assert_eq!(m.things.len(), 7);
    tell(&mut m, 5, without(room(), &["Buds", "Buds ear"]));
    assert_eq!(names(&m), ["Box", "Screen", "Desk", "Radio", "Web"]);
    // Twice in one message is still one thing.
    let mut twice = room();
    twice.things.push(output("Box"));
    tell(&mut m, 6, twice);
    assert_eq!(m.things.len(), 7);
}

/// `audio.name.own`
#[test]
fn what_has_the_name_of_another_is_told_apart() {
    let twins = |state: &State| {
        let m = panel_of(state.clone());
        let twins = m.things.iter().map(|it| (string(&it.told.key), it.twin));
        twins.filter(|it| it.1 != Twin::Alone).collect::<Vec<_>>()
    };
    let named = |key: &str, name: &str, told: Told| Told {
        key: text(key),
        name: text(name),
        ..told
    };
    assert_eq!(twins(&room()), []);
    // A headset and its microphone, by what they are.
    let mut state = with(room(), "Buds ear", |it| it.name = text("Buds"));
    let of = |all: &[(&str, Twin)]| {
        let all = all.iter().map(|(key, twin)| ((*key).to_string(), *twin));
        all.collect::<Vec<_>>()
    };
    let both = of(&[("key Buds", Twin::Kind), ("key Buds ear", Twin::Kind)]);
    assert_eq!(twins(&state), both);
    // With a second pair neither this nor the cable tells all four.
    let second = headset("Buds").map(|it| named(&format!("{} 2", string(&it.key)), "Buds", it));
    state.things.extend(second);
    let mut numbers: Vec<_> = twins(&state).into_iter().map(|it| it.1).collect();
    numbers.sort_by_key(|it| format!("{it:?}"));
    assert_eq!(numbers, [1, 2, 3, 4].map(Twin::Number));

    // Two outputs, by how they are connected.
    let mut state = room();
    let usb = Told {
        link: Link::Usb,
        ..output("Buds")
    };
    state.things.push(named("usb", "Buds", usb));
    let both = of(&[("key Buds", Twin::Link), ("usb", Twin::Link)]);
    assert_eq!(twins(&state), both);

    // Two of a program, by what they play. What is not told, or the same, tells nothing.
    let web = |full: &str| {
        let mut state = room();
        let full = text(full);
        let other = Told {
            full,
            ..player("Web", "Box")
        };
        state.things.push(named("web 2", "Web", other));
        twins(&state)
    };
    let both = of(&[("key Web", Twin::Full), ("web 2", Twin::Full)]);
    assert_eq!(web("Tides"), both);
    let numbers = of(&[("key Web", Twin::Number(1)), ("web 2", Twin::Number(2))]);
    for full in ["", "Web", "Web, all of its name"] {
        assert_eq!(web(full), numbers, "{full:?}");
    }
}

/// `audio.name.own`: a heading of the list, or another part of the panel, has a name too.
#[test]
fn what_is_called_as_a_part_of_the_panel_is_told_apart() {
    let twin = |key: &str, set: &dyn Fn(&mut Told)| {
        let m = panel_of(with(room(), key, set));
        let of = |it: &&Thing| it.told.key == text(&format!("key {key}"));
        m.things.iter().find(of).unwrap().twin
    };
    // What it is tells it from anything but the heading over its own kind.
    assert_eq!(twin("Web", &|it| it.name = text("Sound")), Twin::Kind);
    assert_eq!(twin("Web", &|it| it.name = text("Microphone")), Twin::Kind);
    let heading = |link| {
        twin("Desk", &move |it| {
            (it.name, it.full, it.link) = (text("Microphone"), text("Reed M 2"), link);
        })
    };
    assert_eq!(heading(Link::Usb), Twin::Link);
    assert_eq!(heading(Link::Unknown), Twin::Full);
    let nothing = twin("Web", &|it| {
        (it.name, it.full) = (text("Programs"), text(""))
    });
    assert_eq!(nothing, Twin::Number(1));
}

/// `audio.name.own`: also what was told without a name has one.
#[test]
fn everything_has_a_name() {
    let mut state = with(room(), "Radio", |it| it.name = Vec::new());
    state = with(state, "Web", |it| {
        (it.name, it.full) = (Vec::new(), Vec::new());
        it.goal = Some(Goal {
            key: text("key Hall"),
            name: Vec::new(),
        });
    });
    let m = panel_of(state);
    let all = names(&m);
    assert_eq!(all[5..], ["Radio, all of its name", "key Web"]);
    let goal = m.things[6].told.goal.as_ref().unwrap();
    assert_eq!(string(&goal.name), "key Hall");
}

/// `audio.list.empty`: an empty socket has a row only if the owner wants that, or while the
/// sound goes there. It can be used, for it may not know what is in it.
#[test]
fn an_empty_socket_has_a_row_only_if_wanted() {
    let with_sockets = |mut state: State| {
        state.things.insert(0, empty(output("Plug")));
        state.things.push(empty(microphone("Line")));
        state
    };
    let rows = |m: &Model| -> Vec<_> {
        let name = |id: &ThingId| string(&m.name(*id));
        m.listed().iter().map(name).collect()
    };
    let without = rows(&panel());
    let mut m = panel_of(with_sockets(room()));
    let told = tell(&mut m, 1, with_sockets(room()));
    assert_eq!((rows(&m), told), (without.clone(), Turn::nothing()));
    // Nothing is chosen, sent or led there.
    let plug = id_of(&m, "Plug");
    m.choose(at(2), plug);
    assert_eq!(chosen(&m), "Box");
    m.show_sockets(at(3), true);
    assert_eq!(
        rows(&m),
        [
            "Box", "Buds", "Screen", "Plug", "Desk", "Buds ear", "Line", "Radio", "Web"
        ]
    );
    m.choose(at(4), plug);
    assert_eq!(m.end(m.this().unwrap()), End::Empty);
    let web = id_of(&m, "Web");
    assert!(!m.goals(web).contains(&Goes::To(plug)));
    let turn = m.pull(at(5), web, plug);
    assert_eq!(said(&turn), Some(&Word::Why(Why::EmptySocket)));
    // It can be used, and then has a row in any case.
    let turn = m.wish(at(6), Wish::Use);
    assert_eq!(only(&turn).want, Want::Use);
    done(&mut m, 7, &turn);
    let used = State {
        output: Some(text("key Plug")),
        ..with_sockets(room())
    };
    tell(&mut m, 8, used);
    m.show_sockets(at(9), false);
    assert_eq!(
        (chosen(&m).as_str(), rows(&m)[0].as_str()),
        ("Plug", "Plug")
    );
    assert!(m.goals(web).contains(&Goes::To(plug)));
    // It loses its row with that, and the panel is where it opens.
    tell(&mut m, 10, with_sockets(room()));
    assert_eq!((chosen(&m), rows(&m)), ("Box".into(), without));
}

/// `audio.list.empty`: what is plugged in comes, and what is pulled out goes, though the
/// socket stays.
#[test]
fn what_is_pulled_out_of_its_socket_has_gone() {
    let jack = |plugged: bool, used: bool| {
        let mut state = room();
        let told = output("Jack");
        state.things.push(if plugged { told } else { empty(told) });
        if used {
            state.output = Some(text("key Jack"));
        }
        state
    };
    let mut m = panel_of(jack(false, false));
    let turn = tell(&mut m, 1, jack(true, false));
    assert_eq!(said(&turn), Some(&Word::Came(text("Jack"), false)));
    tell(&mut m, 2, jack(true, true));
    m.open(at(1000));
    assert_eq!(chosen(&m), "Jack");
    m.take(at(1001));
    tell(&mut m, 1002, jack(false, false));
    let went = m.went.clone().unwrap();
    assert_eq!((went.name, went.output), (text("Jack"), true));
    assert_eq!((chosen(&m).as_str(), m.hand), ("Box", None));
    // While it stays in use it is the same: nothing went.
    let mut m = panel_of(jack(true, true));
    let id = id_of(&m, "Jack");
    assert_eq!(tell(&mut m, 1, jack(false, true)), Turn::nothing());
    assert_eq!((id_of(&m, "Jack"), m.went.is_none()), (id, true));
}

/// `audio.list.empty`: a microphone in an empty socket has a row while it is open, or may be.
/// It loses it when it is known to be shut, and then the panel is where it opens.
#[test]
fn an_open_microphone_in_an_empty_socket_has_a_row() {
    let line = |muted| {
        let mut state = room();
        let told = empty(microphone("Line"));
        state.things.push(Told { muted, ..told });
        state
    };
    let listed = |m: &Model| {
        let line = id_of(m, "Line");
        m.listed().contains(&line)
    };
    for (muted, gate) in [(Some(false), Gate::Open), (None, Gate::Unsure)] {
        let mut m = panel_of(line(muted));
        let id = id_of(&m, "Line");
        assert!(!m.sockets && listed(&m), "{muted:?}");
        m.choose(at(1), id);
        assert_eq!(chosen(&m), "Line");
        assert_eq!(m.end(m.this().unwrap()), End::Gate(gate));
        m.show_sockets(at(2), true);
        m.show_sockets(at(3), false);
        assert_eq!(chosen(&m), "Line", "it keeps its row");
        tell(&mut m, 4, line(Some(true)));
        assert_eq!((chosen(&m).as_str(), listed(&m)), ("Box", false));
    }
    // One that is empty and shut has none, and neither has an output that sounds.
    assert!(!listed(&panel_of(line(Some(true)))));
    let mut state = room();
    state.things.push(empty(output("Line")));
    assert!(!listed(&panel_of(state)));
}

/// `audio.list.empty`, `audio.list.chosen`: an answer, too, can show that it is shut. Then the
/// chosen one has no row any more.
#[test]
fn a_microphone_in_an_empty_socket_is_left_when_an_answer_shows_it_shut() {
    let line = |used: &str| {
        let mut state = room();
        state.things.push(empty(microphone("Line")));
        state.microphone = Some(text(&format!("key {used}")));
        state
    };
    for answers in [Reply::Refused, Reply::Unknown] {
        let mut m = panel_of(line("Line"));
        let id = id_of(&m, "Line");
        let opens = m.wish(at(1), Wish::Gate);
        assert_eq!(only(&opens).want, Want::Open);
        // Another one is used by now, but this one may still open.
        tell(&mut m, 2, line("Desk"));
        m.choose(at(1000), id);
        assert_eq!(chosen(&m), "Line");
        let ask = only(&opens).number;
        let answer = News::Answer {
            ask,
            reply: answers,
        };
        m.hear(at(1001), &answer);
        if answers == Reply::Unknown {
            assert_eq!((chosen(&m).as_str(), m.gate(id)), ("Line", Gate::Unsure));
            let shuts = m.wish(at(1002), Wish::Gate);
            tell(&mut m, 1003, line("Desk"));
            done(&mut m, 1004, &shuts);
        }
        assert_eq!(m.gate(id), Gate::Shut);
        assert_eq!(chosen(&m), "Box", "{answers:?}");
    }
}

/// `audio.list.empty`, `audio.mic.shut`: the switch is about every microphone, and names
/// the one that is open.
#[test]
fn an_open_microphone_in_an_empty_socket_is_not_called_shut() {
    let line = |muted| {
        let mut state = room();
        let told = empty(microphone("Line"));
        state.things.push(Told {
            muted: Some(muted),
            ..told
        });
        state
    };
    let mut m = panel_of(line(false));
    assert_eq!((m.is_open(), m.is_to_shut()), (Some(true), true));
    let turn = m.wish(at(1), Wish::Gate);
    assert_eq!(only(&turn).want, Want::Shut);
    tell(&mut m, 2, line(true));
    let turn = done(&mut m, 3, &turn);
    assert_eq!(said(&turn), Some(&Word::Shut(text("Line"), 1)));
    assert_eq!(m.is_open(), Some(false));
}

/// `audio.choice.here`, `audio.list.empty`: an empty socket that is not in use any more is
/// no place to go to.
#[test]
fn the_choice_closes_when_an_empty_socket_is_left() {
    let jack = |used: &str| {
        let mut state = room();
        state.things.push(empty(output("Jack")));
        state.output = Some(text(used));
        state
    };
    let mut m = panel_of(jack("key Jack"));
    let id = id_of(&m, "Jack");
    choose(&mut m, "Web");
    m.take_aim();
    m.move_aim(Walk::Down);
    assert_eq!(m.aim, Some(Goes::To(id)));
    tell(&mut m, 1, jack("key Box"));
    assert_eq!(m.aim, None);
}

/// `audio.list.empty`: it is no way back to music quality.
#[test]
fn an_empty_socket_does_not_bring_music_back() {
    let [buds, ear] = headset("Buds");
    let call = |told| Told { call: true, ..told };
    let all = vec![empty(microphone("Line")), call(buds), call(ear)];
    let mut m = panel_of(state(all, "Buds", "Buds ear"));
    assert_eq!(refused(&mut m, 1, Wish::Music), Why::NoOther);
}

/// `audio.list.most`: whatever the daemon tells, only so much of it is kept.
#[test]
fn no_more_is_kept_than_can_be_shown() {
    let long = |name: &str| format!("{name} ").repeat(100);
    let mut state = room();
    state.things.truncate(3);
    for n in 0..10_000 {
        state.things.push(player(&format!("Program {n}"), "Box"));
        state.things.push(output(&format!("Output {n}")));
        state.things.push(microphone(&format!("Microphone {n}")));
    }
    // What is in use is kept wherever it stands.
    state.things.push(output(&long("Last")));
    state.output = state.things.last().map(|it| it.key.clone());
    state.things.push(microphone("Desk"));
    let start = std::time::Instant::now();
    let mut m = panel_of(state.clone());
    let first = m.clone();
    state.things.reverse();
    tell(&mut m, 5, state.clone());
    let took = start.elapsed();
    assert!(took.as_millis() < 2000, "{took:?} for two messages");
    // At first it is told as the last one, then as the first.
    for m in [&first, &m] {
        assert_eq!(m.microphone, Some(id_of(m, "Desk")));
        let used = m.thing(m.output.unwrap()).unwrap();
        assert_eq!(used.told.key, text(&format!("key {}", long("Last"))));
    }
    let kinds = [Kind::Output, Kind::Microphone, Kind::Program];
    let counts = kinds.map(|kind| (m.all(kind).len(), m.rest.of(kind)));
    let of = |most: usize, all: usize| (most, all - most);
    assert_eq!(counts, [of(40, 10_004), of(40, 10_001), of(120, 10_000)]);
    // Its name is cut, and its key is whole.
    let used = &m.thing(m.output.unwrap()).unwrap().told;
    assert_eq!(
        (used.name.len(), used.name.last()),
        (LONGEST, Some(&u32::from('…')))
    );

    // More are open than are kept: the switch shuts those too, and says so.
    let all = |state: &mut State, muted| {
        let open = state
            .things
            .iter_mut()
            .filter(|it| it.kind == Kind::Microphone);
        open.take(100).for_each(|it| it.muted = muted);
    };
    all(&mut state, Some(false));
    tell(&mut m, 6, state.clone());
    assert_eq!((m.is_open(), m.count_open()), (Some(true), 100));
    assert_eq!(m.rest.open, 60);
    let shut = m.wish(at(7), Wish::Gate);
    assert_eq!(only(&shut).want, Want::Shut);
    done(&mut m, 8, &shut);
    assert_eq!(tell(&mut m, 9, state.clone()).says, vec![]);
    all(&mut state, None);
    tell(&mut m, 10, state.clone());
    assert_eq!(m.is_open(), None);
    all(&mut state, Some(true));
    assert!(matches!(
        said(&tell(&mut m, 11, state)),
        Some(Word::Shut(_, 100))
    ));

    // A key that is longer than any is none.
    let mut state = room();
    state.things[1].key = text(&"k".repeat(LONGEST_KEY + 1));
    let m = panel_of(state);
    assert_eq!((m.all(Kind::Output).len(), m.rest.outputs), (2, 1));
}

/// `audio.list.most`: 40 of a kind are 40 of all of it, empty sockets too. Those go first.
#[test]
fn empty_sockets_have_no_places_of_their_own() {
    let mut state = room();
    for n in 0..60 {
        for (one, what) in [
            (output(&format!("Jack {n}")), output(&format!("Output {n}"))),
            (
                microphone(&format!("Line {n}")),
                microphone(&format!("Microphone {n}")),
            ),
        ] {
            state.things.push(empty(one));
            state.things.push(what);
        }
    }
    // What is in use is kept, also if that is an empty socket behind all others.
    state.things.push(empty(output("Last")));
    state.output = Some(text("key Last"));
    let mut m = panel_of(state.clone());
    let look = |m: &Model| {
        for (kind, all) in [(Kind::Output, 124), (Kind::Microphone, 122)] {
            assert_eq!((m.all(kind).len(), m.rest.of(kind)), (40, all - 40));
        }
        let empty = |it: &&Thing| it.told.empty;
        m.things
            .iter()
            .filter(empty)
            .map(|it| it.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(look(&m), [m.output.unwrap()]);
    // Without any device in use there are no fewer.
    (state.output, state.microphone) = (None, None);
    tell(&mut m, 1, state);
    assert_eq!(look(&m), []);
}

/// `audio.list.most`: a microphone that is open, or may be, is kept before those that are
/// shut.
#[test]
fn open_microphones_are_kept_first() {
    let many = || {
        let mut state = room();
        for n in 0..60 {
            state.things.push(microphone(&format!("Microphone {n}")));
        }
        state.things.push(listener("Talk", "Microphone 53"));
        state
    };
    let stands = |state, muted| with(state, "Microphone 53", |it| it.muted = muted);
    let mut m = panel_of(many());
    assert_eq!(
        (m.all(Kind::Microphone).len(), m.is_open()),
        (40, Some(false))
    );
    for (muted, gate) in [(Some(false), Gate::Open), (None, Gate::Unsure)] {
        let turn = tell(&mut m, 1, stands(many(), muted));
        assert_eq!(turn.says, vec![], "it is not new, it has only got a row");
        let (id, talk) = (id_of(&m, "Microphone 53"), id_of(&m, "Talk"));
        assert_eq!(m.gate(id), gate);
        assert_eq!(m.hears(m.thing(talk).unwrap()), Some(id));
        assert_eq!((m.all(Kind::Microphone).len(), m.rest.open), (40, 0));
    }
    // It was to be opened, and nobody knows whether it was.
    let used = |name: &str| State {
        microphone: Some(text(&format!("key {name}"))),
        ..many()
    };
    let mut m = panel_of(used("Microphone 53"));
    let open = m.wish(at(1), Wish::Gate);
    for ms in [2, 3] {
        tell(&mut m, ms, used("Desk"));
        assert_eq!(m.gate(id_of(&m, "Microphone 53")), Gate::Unsure);
        m.hear(at(ms), &answer(only(&open).number, Reply::Unknown));
    }
}

/// `audio.list.most`: a program that plays or listens is kept before those that rest.
#[test]
fn what_plays_is_kept_first() {
    let mut state = room();
    state.things.truncate(5);
    for n in 0..125 {
        let one = player(&format!("Program {n}"), "Box");
        state.things.push(Told {
            paused: true,
            ..one
        });
    }
    state.things.push(player("Radio", "Box"));
    state.things.push(listener("Talk", "Desk"));
    let m = panel_of(state);
    assert_eq!((m.all(Kind::Program).len(), m.rest.programs), (120, 7));
    assert_eq!(m.playing_on(id_of(&m, "Box")), [id_of(&m, "Radio")]);
    assert_eq!(m.listening_to(id_of(&m, "Desk")), [id_of(&m, "Talk")]);
}

/// `audio.list.order`
#[test]
fn what_is_in_use_stands_first() {
    let mut m = panel();
    let mut state = room();
    state.things.reverse();
    state.output = Some(text("key Screen"));
    state.microphone = Some(text("key Buds ear"));
    tell(&mut m, 5, state);
    let order = ["Screen", "Box", "Buds", "Buds ear", "Desk", "Radio", "Web"];
    assert_eq!(names(&m), order);
}

/// `audio.list.chosen`
#[test]
fn somebody_is_always_chosen() {
    let mut m = panel();
    assert_eq!(chosen(&m), "Box", "the panel opens with the output in use");
    choose(&mut m, "Screen");
    tell(&mut m, 5, without(room(), &["Screen"]));
    assert_eq!(chosen(&m), "Box");
    // The microphone in use went: another one is.
    choose(&mut m, "Desk");
    let mut state = without(room(), &["Desk"]);
    state.microphone = Some(text("key Buds ear"));
    tell(&mut m, 6, state);
    assert_eq!(chosen(&m), "Buds ear");
    tell(&mut m, 7, state_of_nothing());
    assert_eq!((m.this().is_none(), m.bottom()), (true, Bottom::Empty));
    tell(&mut m, 8, room());
    assert_eq!(chosen(&m), "Box");
}

fn state_of_nothing() -> State {
    state(Vec::new(), "", "")
}

// ---- Asking ----

/// `audio.ask.one`
#[test]
fn one_change_at_a_time() {
    let mut m = panel();
    choose(&mut m, "Screen");
    let turn = m.wish(at(1), Wish::Use);
    assert_eq!(only(&turn).want, Want::Use);
    assert_eq!(refused(&mut m, 2, Wish::Mute), Why::Busy);
    assert_eq!(
        refused(&mut m, 3, Wish::Set(Setting::Pause, false)),
        Why::Busy
    );
    choose(&mut m, "Radio");
    assert_eq!(refused(&mut m, 4, Wish::Send), Why::Busy);
    // A level and the microphone go beside it.
    assert_eq!(level_of(&m.wish(at(5), Wish::Quieter)), 95);
    assert_eq!(only(&m.wish(at(6), Wish::Gate)).want, Want::Open);
}

/// `audio.ask.one`: today's daemon ends a mute with every step, so what Escape brings
/// back takes two requests. They go one after the other.
#[test]
fn a_mute_comes_back_after_its_level() {
    let today = |level, muted| {
        let mut state = state(vec![output("Box"), microphone("Desk")], "Box", "Desk");
        state.whole = false;
        with(state, "Box", |it| {
            (it.level, it.muted) = (Some(level), Some(muted))
        })
    };
    let back = || {
        let mut m = panel_of(today(60, true));
        m.take(at(0));
        let turn = key(&mut m, down());
        assert_eq!(only(&turn).want, Want::Step(-5));
        done(&mut m, 1, &turn);
        tell(&mut m, 2, today(55, false));
        let turn = give_back(&mut m);
        assert_eq!(only(&turn).want, Want::Step(5));
        let turn = done(&mut m, 3, &turn);
        assert_eq!(only(&turn).want, Want::Mute(true));
        (m, turn)
    };
    let (mut m, turn) = back();
    let id = id_of(&m, "Box");
    tell(&mut m, 4, today(60, false));
    assert!(m.wait(id).is_some(), "it is not muted yet");
    done(&mut m, 5, &turn);
    tell(&mut m, 6, today(60, true));
    assert_eq!(m.wait(id), None);

    // What becomes of the mute is said of the mute; the level holds.
    let muting = Doing::Muting(id, true);
    for reply in [Reply::Refused, Reply::Unknown] {
        let (mut m, turn) = back();
        let turn = m.hear(at(4), &answer(only(&turn).number, reply));
        let word = match reply {
            Reply::Refused => Word::NotDone(muting, text("Box"), vec![]),
            _ => Word::NoAnswer(muting, text("Box"), vec![]),
        };
        assert_eq!((said(&turn), m.is_level_unsure(id)), (Some(&word), false));
    }

    // Only the mute has to come back.
    let mut m = panel_of(today(60, true));
    m.take(at(0));
    let turn = key(&mut m, down());
    done(&mut m, 1, &turn);
    let turn = key(&mut m, up());
    done(&mut m, 2, &turn);
    tell(&mut m, 3, today(60, false));
    assert_eq!(only(&give_back(&mut m)).want, Want::Mute(true));
}

/// `audio.level.one`: what the hand wants while the mute is on its way is not lost when
/// that is never answered.
#[test]
fn a_level_wanted_during_a_mute_is_sent_when_nobody_answers() {
    let today = |level, muted| {
        let mut state = state(vec![output("Box"), microphone("Desk")], "Box", "Desk");
        state.whole = false;
        with(state, "Box", |it| {
            (it.level, it.muted) = (Some(level), Some(muted))
        })
    };
    let mut m = panel_of(today(60, true));
    m.take(at(0));
    let step = key(&mut m, down());
    done(&mut m, 1, &step);
    tell(&mut m, 2, today(55, false));
    let back = give_back(&mut m);
    let mute = done(&mut m, 3, &back);
    assert_eq!(only(&mute).want, Want::Mute(true));
    m.take(at(4));
    assert_eq!(key(&mut m, down()).asks, vec![]);
    let turn = m.pass(at(3 + ANSWER_MS));
    assert_eq!((&only(&turn).want, &turn.says), (&Want::Step(-5), &vec![]));
    done(&mut m, 6000, &turn);
    tell(&mut m, 6001, today(55, false));
    assert_eq!((m.waits.len(), m.unsure_levels.len()), (0, 0));
}

/// `audio.level.back`: with today's daemon a step is done when it is told, not when it is
/// answered. Until then Escape has something to bring back.
#[test]
fn a_step_that_was_not_told_yet_is_brought_back() {
    let mut state = state(vec![output("Box"), microphone("Desk")], "Box", "Desk");
    state.whole = false;
    let mut m = panel_of(state);
    m.take(at(0));
    let turn = key(&mut m, up());
    done(&mut m, 1, &turn);
    assert_eq!(only(&give_back(&mut m)).want, Want::Step(-5));
}

/// `audio.mute.moves`, also right after Escape has asked for the mute again.
#[test]
fn a_level_moved_after_escape_sounds() {
    let muted = || with(room(), "Box", |it| it.muted = Some(true));
    let mut m = panel_of(muted());
    m.take(at(0));
    let turn = key(&mut m, down());
    done(&mut m, 1, &turn);
    tell(&mut m, 2, with(room(), "Box", |it| it.level = Some(55)));
    let back = give_back(&mut m);
    m.take(at(3));
    key(&mut m, down());
    let next = done(&mut m, 4, &back);
    let level = |to, muted| Want::Level { to, muted };
    assert_eq!(only(&next).want, level(55, Some(false)));
    // And Escape brings back what the first one had brought back.
    give_back(&mut m);
    let last = done(&mut m, 5, &next);
    assert_eq!(only(&last).want, level(60, Some(true)));
}

/// `audio.mute.apart`: a level that was moved just before does not end a new mute.
#[test]
fn a_mute_is_not_undone_by_a_level_before_it() {
    let mut m = panel_of(with(room(), "Box", |it| it.muted = Some(true)));
    let id = id_of(&m, "Box");
    m.take(at(0));
    let first = key(&mut m, down());
    key(&mut m, down());
    tell(&mut m, 1, with(room(), "Box", |it| it.level = Some(55)));
    let mute = m.wish(at(2), Wish::Mute);
    assert_eq!(only(&mute).want, Want::Mute(true));
    let next = done(&mut m, 3, &first);
    let muted = Some(true);
    assert_eq!(only(&next).want, Want::Level { to: 50, muted });

    // Nor is the level in doubt because it is muted by now.
    let mut m = panel_of(with(room(), "Box", |it| it.muted = Some(true)));
    let level = m.wish(at(0), Wish::Louder);
    tell(&mut m, 1, with(room(), "Box", |it| it.level = Some(65)));
    let mute = m.wish(at(2), Wish::Mute);
    done(&mut m, 3, &level);
    let muted = |it: &mut Told| (it.level, it.muted) = (Some(65), Some(true));
    tell(&mut m, 4, with(room(), "Box", muted));
    done(&mut m, 5, &mute);
    assert_eq!((m.wait(id), &m.errand), (None, &None));
}

/// `audio.ask.offered`
#[test]
fn what_is_not_offered_is_not_asked() {
    let mut m = panel();
    assert_eq!(refused(&mut m, 1, Wish::Use), Why::InUse);
    assert_eq!(refused(&mut m, 1, Wish::Send), Why::OnlyPrograms);
    assert_eq!(refused(&mut m, 1, Wish::Bluetooth), Why::NotBluetooth);
    assert_eq!(refused(&mut m, 1, Wish::Music), Why::NoCall);
    assert_eq!(refused(&mut m, 1, Wish::Check), Why::NothingUnsure);
    assert_eq!(
        refused(&mut m, 1, Wish::Set(Setting::Pause, true)),
        Why::Same
    );
    // At its loudest a mute that nobody has told is no reason to offer more.
    m.things[0].told.level = Some(100);
    m.things[0].told.muted = None;
    assert_eq!(refused(&mut m, 1, Wish::Louder), Why::AtMost);
    m.things[0].told.muted = Some(true);
    assert!(m.wish(at(1), Wish::Louder).asks.len() == 1);
    assert_eq!(refused(&mut m, 1, Wish::Louder), Why::AtMost);
    choose(&mut m, "Radio");
    assert_eq!(refused(&mut m, 1, Wish::Use), Why::IsProgram);
    assert_eq!(refused(&mut m, 1, Wish::Bluetooth), Why::ProgramNoBluetooth);
    choose(&mut m, "Buds ear");
    m.settings.calls = Some(false);
    assert_eq!(refused(&mut m, 1, Wish::Use), Why::CallsOff);

    // Today's daemon has steps of the output, and the two mutes.
    let mut today = state(vec![output("Box"), microphone("Desk")], "Box", "Desk");
    today.whole = false;
    today.things[1].level = None;
    let mut m = panel_of(today);
    let turn = m.wish(at(1), Wish::Louder);
    assert_eq!(only(&turn).want, Want::Step(5));
    m.take(m.now);
    let turn = key(&mut m, LevelKey::Digit(3));
    assert_eq!(said(&turn), Some(&Word::Why(Why::OnlySteps)));
    choose(&mut m, "Desk");
    assert_eq!(refused(&mut m, 2, Wish::Level), Why::NoMicrophoneLevel);
}

/// `audio.ask.truth`
#[test]
fn done_is_said_when_it_is_told() {
    let mut m = panel();
    choose(&mut m, "Screen");
    let turn = m.wish(at(1), Wish::Use);
    assert_eq!(done(&mut m, 2, &turn), Turn::nothing());
    assert_eq!(m.bottom(), Bottom::Errand);
    let mut state = room();
    state.output = Some(text("key Screen"));
    let turn = tell(&mut m, 3, state);
    assert_eq!(
        said(&turn),
        Some(&Word::SoundOn {
            name: text("Screen"),
            level: Some(60),
            muted: false
        })
    );
    assert_eq!(m.guard, 0, "that was asked for");

    choose(&mut m, "Radio");
    m.take_aim();
    m.move_aim(Walk::Down);
    let screen = id_of(&m, "Screen");
    assert_eq!(m.aim, Some(Goes::To(screen)));
    let turn = m.send_aim(at(4));
    assert_eq!(only(&turn).want, Want::Send(Some(text("key Screen"))));
    let mut state = with(room(), "Radio", |it| {
        it.goal = Some(Goal {
            key: text("key Screen"),
            name: text("Screen"),
        });
    });
    state.output = Some(text("key Screen"));
    let turn = tell(&mut m, 5, state);
    assert!(matches!(
        said(&turn),
        Some(Word::Sent { follows: false, .. })
    ));
    assert_eq!(m.pin(m.this().unwrap()), Pin::Stays);
}

/// `audio.ask.end`
#[test]
fn nothing_is_under_way_for_ever() {
    for (name, wish) in [
        ("Screen", Wish::Use),
        ("Box", Wish::Mute),
        ("Box", Wish::Louder),
        ("Box", Wish::Gate),
        ("Box", Wish::Read),
        ("Box", Wish::Set(Setting::Pause, false)),
    ] {
        for answered in [false, true] {
            let mut m = panel();
            choose(&mut m, name);
            let turn = m.wish(at(0), wish);
            if answered {
                done(&mut m, 1, &turn);
            }
            m.pass(at(ANSWER_MS.max(SHOW_MS) * 3));
            let left = (&m.errand, &m.turning, &m.reading, m.waits.len());
            assert_eq!(left, (&None, &None, &None, 0), "{wish:?}");
            assert_eq!(m.due(), None);
        }
    }
}

/// `audio.ask.end`: an answer is waited for from the moment of the request, however long
/// nothing happened before.
#[test]
fn the_hand_has_all_the_time_there_is() {
    let asked = |m: &Model| m.waits[0].until;
    let held = || {
        let mut m = panel();
        m.take(m.now);
        m
    };
    let late = at(60_000);
    let until = late.ms + ANSWER_MS;
    let mut m = held();
    m.level_key(late, down());
    assert_eq!(asked(&m), until);
    let mut m = held();
    m.grab(late, on(20));
    assert_eq!(asked(&m), until);
    let mut m = held();
    m.grab(at(1), on(60));
    m.drag(late, on(20));
    assert_eq!(asked(&m), until);
    let mut m = held();
    key(&mut m, LevelKey::Digit(7));
    m.keep(late);
    assert_eq!(asked(&m), until);
    // What is given back too, by Escape or by another row.
    for by_a_row in [false, true] {
        let mut m = held();
        let sent = key(&mut m, down());
        done(&mut m, 1, &sent);
        tell(&mut m, 2, with(room(), "Box", |it| it.level = Some(55)));
        match by_a_row {
            true => m.choose(late, id_of(&m, "Web")),
            false => m.give_back(late),
        };
        assert_eq!(asked(&m), until);
    }
    // And nothing counts as just muted for ever.
    let mut m = panel();
    m.take(m.now);
    tell(&mut m, 100, with(room(), "Box", |it| it.muted = Some(true)));
    assert_eq!(level_of(&m.level_key(late, down())), 55);
}

/// `audio.ask.doubt`
#[test]
fn what_is_not_confirmed_is_shown_so_until_it_is_read() {
    let mut m = panel();
    let id = id_of(&m, "Box");
    let turn = m.wish(at(1), Wish::Louder);
    let turn = m.hear(at(2), &answer(only(&turn).number, Reply::Unknown));
    assert!(matches!(said(&turn), Some(Word::LevelUnsure(_, 65))));
    assert_eq!(m.end(m.this().unwrap()), End::Unsure(Some(60)));
    assert_eq!(m.bottom(), Bottom::UnsureLevel(id, Some(60)));
    assert_eq!(refused(&mut m, 3, Wish::Louder), Why::Unsure);
    let turn = m.wish(at(4), Wish::Check);
    assert_eq!(only(&turn).want, Want::Read);
    // The answer alone says nothing about the level.
    let mut early = m.clone();
    done(&mut early, 5, &turn);
    assert_eq!(early.end(early.this().unwrap()), End::Unsure(Some(60)));
    tell(&mut m, 5, room());
    let turn = done(&mut m, 5, &turn);
    assert!(matches!(said(&turn), Some(Word::LevelIs { level: 60, .. })));
    assert_eq!(m.end(m.this().unwrap()), End::Level(Some(60)));
}

/// `audio.mic.known`, `audio.ask.doubt`: what was read before says nothing about after.
#[test]
fn only_a_later_reading_ends_a_doubt() {
    let mut m = panel();
    let id = id_of(&m, "Desk");
    let read = m.wish(at(100), Wish::Read);
    let open = m.wish(at(200), Wish::Gate);
    m.hear(at(300), &answer(only(&open).number, Reply::Unknown));
    // That is how it was at 100.
    tell(&mut m, 400, room());
    done(&mut m, 400, &read);
    assert_eq!((m.gate(id), m.is_open()), (Gate::Unsure, None));
    let read = m.wish(at(500), Wish::Check);
    tell(&mut m, 600, room());
    let turn = done(&mut m, 600, &read);
    assert_eq!(said(&turn), Some(&Word::GateIs(text("Desk"), false)));
    assert_eq!(m.gate(id), Gate::Shut);

    // The same for a level.
    let read = m.wish(at(1000), Wish::Read);
    let level = m.wish(at(1001), Wish::Louder);
    m.hear(at(1002), &answer(only(&level).number, Reply::Unknown));
    tell(&mut m, 1003, room());
    done(&mut m, 1003, &read);
    assert_eq!(m.end(m.this().unwrap()), End::Unsure(Some(60)));
}

// ---- What others do ----

/// `audio.keys.guard`
#[test]
fn a_key_that_was_meant_for_what_went_does_nothing() {
    let mut on_buds = room();
    on_buds.output = Some(text("key Buds"));
    let mut m = panel_of(on_buds);
    assert_eq!(chosen(&m), "Buds");
    tell(&mut m, 5000, without(room(), &["Buds", "Buds ear"]));
    assert_eq!((chosen(&m), m.bottom()), ("Box".into(), Bottom::Went));
    assert_eq!(string(&m.went.as_ref().unwrap().name), "Buds");
    assert_eq!(refused(&mut m, 5300, Wish::Mute), Why::JustChanged);
    // Once is enough.
    assert_eq!(only(&m.wish(at(5350), Wish::Mute)).want, Want::Mute(true));

    // Time ends it too.
    let mut m = panel();
    let mut state = room();
    state.output = Some(text("key Screen"));
    tell(&mut m, 5000, state);
    let turn = m.wish(at(5000 + GUARD_MS), Wish::Mute);
    assert_eq!(only(&turn).want, Want::Mute(true));
}

/// A program that was muted elsewhere does not sound again by a key that was on its way.
#[test]
fn what_others_mute_stays_muted_for_a_moment() {
    let mut m = panel();
    let muted = || with(room(), "Box", |it| it.muted = Some(true));
    tell(&mut m, 1000, muted());
    assert!(m.wish(at(1100), Wish::Louder).asks.is_empty());
    let turn = m.wish(at(1200), Wish::Louder);
    assert_eq!(level_of(&turn), 65);

    // A mute that Escape has brought back is no one else's.
    let mut m = panel_of(muted());
    m.take(at(0));
    let turn = key(&mut m, down());
    done(&mut m, 1, &turn);
    tell(&mut m, 2, with(room(), "Box", |it| it.level = Some(55)));
    give_back(&mut m);
    tell(&mut m, 3, muted());
    m.take(at(4));
    assert_eq!(said(&m.level_key(at(5), up())), None);
    assert_eq!(m.hand.unwrap().level, 65);
}

/// `audio.calls.first`
#[test]
fn call_quality_is_announced() {
    let mut m = panel();
    choose(&mut m, "Buds ear");
    let turn = m.wish(at(1), Wish::Use);
    assert_eq!(said(&turn), Some(&Word::BringsCalls(text("Buds"), false)));
    assert_eq!(turn.asks, vec![]);
    let turn = m.wish(at(2), Wish::Use);
    assert_eq!(only(&turn).want, Want::Use);

    // And back again, by the microphone that belongs to no headset.
    let mut state = with(room(), "Buds", |it| it.call = true);
    state.microphone = Some(text("key Buds ear"));
    let mut m = panel_of(state);
    let turn = m.wish(at(1), Wish::Music);
    assert_eq!(string(&only(&turn).key), "key Desk");
}

/// A headset that goes takes its two devices with it, and is named once.
#[test]
fn a_headset_goes_once() {
    let mut on_buds = room();
    on_buds.output = Some(text("key Buds"));
    on_buds.microphone = Some(text("key Buds ear"));
    let on_buds = with(on_buds, "Radio", |it| it.at = Some(text("key Buds")));
    let mut m = panel_of(on_buds);
    tell(&mut m, 100, without(room(), &["Buds", "Buds ear"]));
    let went = m.went.clone().unwrap();
    assert_eq!(string(&went.name), "Buds");
    assert!(went.output && went.microphone);
    assert_eq!(went.programs, vec![id_of(&m, "Radio")]);
}

/// `audio.lost.grace`
#[test]
fn a_service_that_starts_again_is_not_seen() {
    let mut m = panel();
    let turn = m.hear(at(100), &News::Down);
    assert_eq!((turn.says, m.stage()), (vec![], Stage::Things));
    assert_eq!(refused(&mut m, 200, Wish::Mute), Why::Down);
    let turn = tell(&mut m, 900, room());
    assert_eq!((turn.says, m.service), (vec![], Service::Well));

    m.hear(at(2000), &News::Down);
    assert_eq!(m.due(), Some(at(2000 + LOST_MS).ms));
    let turn = m.pass(at(2000 + LOST_MS));
    assert_eq!((turn.says, m.stage()), (vec![Word::Gone], Stage::Down));
    assert_eq!((m.is_open(), m.due()), (None, None));
    let turn = tell(&mut m, 9000, room());
    assert_eq!(turn.says, vec![Word::Back]);
}

/// `audio.lost.grace`, `audio.ask.one`, `audio.keys.guard`: the hand asks for nothing that
/// a key could not ask for.
#[test]
fn the_hand_is_stopped_by_what_stops_a_key() {
    let why = |turn: &Turn| match said(turn) {
        Some(Word::Why(why)) if turn.asks.is_empty() => *why,
        other => panic!("not stopped: {other:?}, {:?}", turn.asks),
    };
    let lost = || {
        let mut m = panel();
        m.hear(at(100), &News::Down);
        (m, Why::Down)
    };
    let busy = || {
        let mut m = panel();
        m.wish(at(100), Wish::Mute);
        (m, Why::Busy)
    };
    let changed = || {
        let mut m = panel();
        let mut state = room();
        state.output = Some(text("key Screen"));
        tell(&mut m, 100, state);
        (m, Why::JustChanged)
    };
    for (mut m, stops) in [lost(), busy(), changed()] {
        let turn = m.take(at(200));
        assert_eq!((why(&turn), m.hand), (stops, None));
    }
    // It was taken before that.
    let held = |ms: u64| {
        let mut m = panel();
        m.take(at(1));
        m.grab(at(1), on(60));
        m.wish(at(ms), Wish::Mute);
        m
    };
    assert_eq!(why(&held(2).level_key(at(3), down())), Why::Busy);
    assert_eq!(why(&held(2).grab(at(3), on(20))), Why::Busy);
    assert_eq!(why(&held(2).drag(at(3), on(20))), Why::Busy);
    let mut m = held(2);
    let digit = m.level_key(at(3), LevelKey::Digit(7));
    assert_eq!(why(&digit), Why::Busy);

    // F5 too, until it is certain that the daemon is gone.
    let (mut m, _) = lost();
    assert_eq!(refused(&mut m, 200, Wish::Read), Why::Down);
    let turn = m.wish(at(100 + LOST_MS), Wish::Read);
    assert_eq!(only(&turn).want, Want::Read);
}

/// `audio.choice.here`
#[test]
fn an_open_choice_has_only_what_is_here() {
    let goal = |name: &str| Goal {
        key: text(&format!("key {name}")),
        name: text(name),
    };
    let waits = || with(room(), "Radio", |it| it.goal = Some(goal("Hall")));
    let aims = || {
        let mut m = panel_of(waits());
        choose(&mut m, "Radio");
        m.take_aim();
        assert_eq!(m.aim, Some(Goes::Away));
        m
    };
    // What it waits for comes: the marker is still on that.
    let mut m = aims();
    let mut state = waits();
    state.things.push(output("Hall"));
    tell(&mut m, 1, state);
    assert_eq!(m.aim, Some(Goes::To(id_of(&m, "Hall"))));
    assert_eq!(m.send_aim(at(2)), Turn::nothing(), "it goes there already");
    // It does not wait any more, or it does not play.
    let mut m = aims();
    tell(&mut m, 1, room());
    assert_eq!(m.aim, Some(Goes::Follows));
    let mut m = aims();
    tell(&mut m, 1, with(waits(), "Radio", |it| it.plays = false));
    assert_eq!(m.aim, None);
    // Another output that was looked at goes.
    let mut m = aims();
    m.aim = Some(Goes::To(id_of(&m, "Screen")));
    tell(&mut m, 1, without(waits(), &["Screen"]));
    assert_eq!(m.aim, None);

    // The marked program stays, but only listens from now on, or only plays.
    let mut both = room();
    let at = Some(text("key Box"));
    let talk = listener("Talk", "Desk");
    let plays = true;
    both.things.push(Told { plays, at, ..talk });
    type Stop = fn(&mut Told);
    let stops: [(&str, Stop); 2] = [
        ("Box", |it| it.plays = false),
        ("Desk", |it| it.listens = false),
    ];
    for (device, stop) in stops {
        let mut m = panel_of(both.clone());
        choose(&mut m, device);
        m.look = Some(id_of(&m, "Talk"));
        tell(&mut m, 1, both.clone());
        assert!(m.look.is_some());
        tell(&mut m, 2, with(both.clone(), "Talk", stop));
        assert_eq!(m.look, None, "{device}");
    }
}

/// `audio.seats.seen`
#[test]
fn seven_have_a_seat() {
    let seen = |count, from, marked| {
        let it = window(count, from, marked);
        (it.from, it.shown, it.after)
    };
    assert_eq!(seen(7, 3, None), (0, 7, 0));
    assert_eq!(seen(9, 0, None), (0, 7, 2));
    assert_eq!(seen(9, 0, Some(8)), (2, 7, 0));
    assert_eq!(seen(9, 2, Some(0)), (0, 7, 2));
    assert_eq!(seen(9, 1, Some(4)), (1, 7, 1));
}

/// `audio.ask.offered`: sound is sent only where it can come out.
#[test]
fn a_program_goes_only_to_an_output() {
    let mut m = panel();
    let radio = id_of(&m, "Radio");
    let gone = ThingId(900);
    for to in [id_of(&m, "Desk"), id_of(&m, "Web"), gone] {
        let turn = m.pull(at(1), radio, to);
        assert_eq!(said(&turn), Some(&Word::Why(Why::NoOutput)));
        assert_eq!((turn.asks, &m.errand), (vec![], &None));
    }
}

/// Where a program can go, and what would move.
#[test]
fn a_program_can_wait_for_what_is_not_here() {
    let away = Goal {
        key: text("key Hall"),
        name: text("Hall"),
    };
    let mut m = panel_of(with(room(), "Radio", |it| it.goal = Some(away)));
    choose(&mut m, "Radio");
    let radio = id_of(&m, "Radio");
    assert_eq!(m.pin(m.this().unwrap()), Pin::Waits);
    assert_eq!(m.goals(radio).last(), Some(&Goes::Away));
    let screen = id_of(&m, "Screen");
    assert_eq!(m.would_move(screen), vec![radio, id_of(&m, "Web")]);
    let doing = Doing::Sending(radio, Goes::To(screen));
    let turn = m.pull(at(1), radio, screen);
    assert_eq!(turn.asks.len(), 1);
    assert_eq!(m.errand.as_ref().unwrap().doing, doing);
}
