//! A test for each promise in `../../SPECS.md`, section 4, with the promise's name.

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
use media_core::model::{ANSWER_MS, Doing, Model, SHOW_MS, Service};
use media_core::seam::{Buttons, Can, Kind, News, Reply, Rules, Spot, Told, Want};
use media_core::show::{
    Bottom, Colour, Figures, Main, Mark, OnBar, Rest, Say, Stage, Stand, Why, Wish, Word,
    by_seconds,
};
use media_core::text::Text;
use media_core::time::{Typed, next_mark, next_second, place_at, step_of_marks, under_the_hand};

fn titles(m: &Model) -> Vec<Text> {
    m.players.iter().map(|p| p.title.clone()).collect()
}

// The place

#[test]
fn media_place_end() {
    let spot = Spot { at: 0, seen: 0 };
    assert_eq!(place_at(spot, 1000, true, Some(5_000), 4_999), 4_999);
    assert_eq!(place_at(spot, 1000, true, Some(5_000), 5_001), 5_000);
    assert_eq!(place_at(spot, 1000, true, Some(5_000), u64::MAX), 5_000);
    // A player that tells a place past the end is not believed.
    let mut wrong = told("a", "Gravel Road", false, 1000);
    wrong.place = Some(Spot {
        at: 999_999,
        seen: 1000,
    });
    let m = open(vec![wrong], None);
    assert_eq!(m.place(player(&m, "a")), Some(200_000));
}

#[test]
fn media_place_still() {
    let mut m = open(vec![told("a", "Gravel Road", false, 1000)], Some("a"));
    m.pass(90_000);
    assert_eq!(m.place(player(&m, "a")), Some(60_000));
}

#[test]
fn media_place_known() {
    let mut m = open(vec![told("a", "Gravel Road", true, 1000)], Some("a"));
    m.pass(11_000);
    assert_eq!(m.place(player(&m, "a")), Some(70_000));
    m.hear(11_000, &News::Silent(529));
    m.pass(60_000);
    assert_eq!(m.place(player(&m, "a")), Some(70_000));
    assert_eq!(m.stand(player(&m, "a")), Stand::Played);

    // The same while nobody knows whether it was paused.
    let mut m = open(vec![told("a", "Gravel Road", true, 1000)], Some("a"));
    m.wish(2_000, Wish::PlayOrPause);
    m.pass(2_000 + ANSWER_MS);
    let then = m.place(player(&m, "a"));
    m.pass(60_000);
    assert_eq!(m.place(player(&m, "a")), then);
}

#[test]
fn media_place_forward() {
    let spot = Spot {
        at: 1_500,
        seen: 10_000,
    };
    let mut before = 0;
    for now in (0..40_000).step_by(7) {
        let place = place_at(spot, 1250, true, Some(30_000), now);
        assert!(place >= before);
        before = place;
    }
    // Before it was read no time has passed.
    assert_eq!(place_at(spot, 1000, true, None, 0), 1_500);
}

#[test]
fn media_place_wake() {
    let spot = Spot {
        at: 1_500,
        seen: 10_000,
    };
    assert_eq!(next_second(spot, 1000, None, 10_000), Some(10_500));
    assert_eq!(next_second(spot, 1000, None, 10_500), Some(11_500));
    // At one and a quarter times the speed, a second takes 800 ms.
    assert_eq!(next_second(spot, 1250, None, 10_400), Some(11_200));
    // The end is something to show; after it nothing changes.
    assert_eq!(next_second(spot, 1000, Some(1_700), 10_000), Some(10_200));
    assert_eq!(next_second(spot, 1000, Some(1_700), 10_200), None);
    // Nothing plays: the panel sleeps.
    let m = open(vec![told("a", "Gravel Road", false, 1000)], None);
    assert_eq!(m.due(), None);
}

// The list

#[test]
fn media_list_once() {
    let twice = vec![
        told("a", "Gravel Road", true, 1000),
        told("a", "Paper Lanterns", false, 1000),
        told("b", "Dune Radio", false, 1000),
    ];
    let m = open(twice, None);
    assert_eq!(titles(&m), [text("Gravel Road"), text("Dune Radio")]);
    assert!(m.players[0].id != m.players[1].id);
}

#[test]
fn media_list_still() {
    let mut m = open(
        vec![
            told("a", "Gravel Road", false, 1000),
            told("b", "Paper Lanterns", true, 1000),
            told("c", "Dune Radio", false, 1000),
        ],
        Some("c"),
    );
    // What plays, what has the bar, the rest.
    let order = [
        text("Paper Lanterns"),
        text("Dune Radio"),
        text("Gravel Road"),
    ];
    assert_eq!(titles(&m), order);
    // Another one plays now, and the daemon tells them in another order.
    m.hear(
        2000,
        &news(
            vec![
                told("d", "The orchard", true, 2000),
                told("c", "Dune Radio", false, 2000),
                told("a", "Gravel Road", true, 2000),
                told("b", "Paper Lanterns", false, 2000),
            ],
            Some("a"),
        ),
    );
    assert_eq!(titles(&m)[..3], order);
    assert_eq!(titles(&m)[3], text("The orchard"));
    // Opened again, the order is made anew.
    m.open(3000);
    assert_eq!(titles(&m)[2], text("Paper Lanterns"));
}

#[test]
fn media_list_chosen() {
    let mut m = Model::new(RULES, true);
    assert_eq!(m.chosen, None);
    assert_eq!(m.stage(), Stage::New);
    m.hear(0, &news(vec![chime("a", false, 0)], None));
    assert!(m.is_chosen(id(&m, "a")));
    m.wish(0, Wish::ShowShort(false));
    assert_eq!(m.chosen, None);
    assert_eq!(m.stage(), Stage::Hidden(1));
    assert_eq!(m.main(), Main::Settings);
    // A search finds it, and then it can be seen.
    m.search(true);
    assert!(m.is_chosen(id(&m, "a")));
    m.search(false);
    assert!(m.is_chosen(id(&m, "a")));
    assert_eq!(m.stage(), Stage::Players);
}

#[test]
fn media_short_found() {
    let music = told("b", "Dune Radio", false, 0);
    let mut m = open(vec![music, chime("a", false, 0)], Some("b"));
    m.wish(0, Wish::ShowShort(false));
    assert!(!m.is_shown(player(&m, "a")));
    m.search(true);
    m.choose(id(&m, "a"));
    m.search(false);
    assert!(m.is_chosen(id(&m, "a")));
    assert!(m.is_shown(player(&m, "a")));
    m.choose(id(&m, "b"));
    assert!(!m.is_shown(player(&m, "a")));
    // Hiding them once more hides also the one that was found.
    m.search(true);
    m.choose(id(&m, "a"));
    m.search(false);
    m.wish(0, Wish::ShowShort(false));
    assert!(m.is_chosen(id(&m, "b")));
}

#[test]
fn what_has_ended_has_ended_also_when_the_service_is_silent() {
    let mut one = told("a", "Gravel Road", false, 1000);
    one.place = Some(Spot {
        at: 200_000,
        seen: 1000,
    });
    let mut m = open(vec![one], None);
    assert_eq!(m.stand(player(&m, "a")), Stand::Ended);
    m.hear(2000, &News::Silent(1000));
    assert_eq!(m.stand(player(&m, "a")), Stand::Ended);
}

#[test]
fn media_list_closed() {
    let a = || told("a", "Gravel Road", true, 1000);
    let b = || told("b", "Dune Radio", false, 1000);
    let mut m = open(vec![a(), b()], Some("a"));
    let turn = m.hear(5000, &news(vec![b()], None));
    let closed = Word::Closed {
        app: text("A"),
        follows: false,
        lost: false,
    };
    assert_eq!(turn.says, Some(closed));
    assert_eq!(m.players.len(), 2);
    assert_eq!(m.stand(player(&m, "a")), Stand::Closed);
    // It stays where it was.
    m.pass(50_000);
    assert_eq!(m.place(player(&m, "a")), Some(64_000));
    assert_eq!(
        m.bottom(false, false).say,
        Say::Closed(id(&m, "a"), Some(64))
    );
    assert_eq!(m.why(Wish::PlayOrPause), Some(Why::Closed(id(&m, "a"))));
    // Once another is chosen it goes.
    m.choose(id(&m, "b"));
    assert_eq!(m.players.len(), 1);
    // One that is not chosen goes at once, and nothing is said.
    let mut m = open(vec![a(), b()], Some("a"));
    let turn = m.hear(5000, &news(vec![a()], Some("a")));
    assert_eq!(turn.says, None);
    assert_eq!(m.players.len(), 1);
}

#[test]
fn a_player_that_is_opened_again_keeps_its_row() {
    let a = |plays| told("a", "Gravel Road", plays, 1000);
    let mut m = open(vec![a(true)], Some("a"));
    let before = id(&m, "a");
    m.hear(2000, &news(vec![], None));
    assert_eq!(m.stage(), Stage::Players);
    m.hear(3000, &news(vec![a(false)], Some("a")));
    assert_eq!(id(&m, "a"), before);
    assert_eq!(m.stand(player(&m, "a")), Stand::Paused);
}

#[test]
fn media_bar_one() {
    let mut m = open(
        vec![
            told("a", "Gravel Road", true, 1000),
            told("b", "Dune Radio", true, 1000),
        ],
        Some("b"),
    );
    assert_eq!(m.on_bar(player(&m, "a")), OnBar::No);
    assert_eq!(m.on_bar(player(&m, "b")), OnBar::Follows);
    m.hear(1500, &kept(vec![told("b", "Dune Radio", true, 1000)], "b"));
    assert_eq!(m.on_bar(player(&m, "b")), OnBar::Kept);
    // A name of nobody is nobody.
    m.hear(
        2000,
        &news(vec![told("b", "Dune Radio", true, 2000)], Some("x")),
    );
    assert_eq!(m.bar, None);
}

// Requests

#[test]
fn media_ask_can() {
    let nothing = Can {
        play: false,
        pause: false,
        seek: false,
        next: false,
        previous: false,
        raise: false,
    };
    for plays in [true, false] {
        let mut a = told("a", "Dune Radio", plays, 1000);
        a.can = nothing;
        let mut m = open(vec![a], Some("a"));
        let a = id(&m, "a");
        for (wish, why) in [
            (Wish::Raise, Why::NoWindow(a)),
            (Wish::Previous, Why::NoPrevious(a)),
            (Wish::Next, Why::NoNext(a)),
            (Wish::Hop(30), Why::NoSeek(a)),
            (Wish::Aim, Why::NoSeek(a)),
            (
                Wish::PlayOrPause,
                if plays {
                    Why::NoPause(a)
                } else {
                    Why::NoPlay(a)
                },
            ),
            (
                Wish::PauseAll,
                if plays { Why::NoPause(a) } else { Why::Quiet },
            ),
        ] {
            let turn = m.wish(5000, wish);
            assert_eq!(turn.says, Some(Word::Why(why)));
            assert!(turn.asks.is_empty());
        }
    }
}

#[test]
fn media_ask_offered() {
    let mut m = open(
        vec![
            told("a", "Gravel Road", false, 1000),
            told("b", "Dune Radio", false, 1000),
        ],
        Some("a"),
    );
    for (wish, want) in [
        (Wish::PlayOrPause, Want::Play),
        (Wish::Previous, Want::Previous),
        (Wish::Next, Want::Next),
        (
            Wish::Hop(30),
            Want::Go {
                to: 90_000,
                by: Some(30),
            },
        ),
        (
            Wish::Hop(-30),
            Want::Go {
                to: 30_000,
                by: Some(-30),
            },
        ),
        (Wish::Raise, Want::Raise),
        (Wish::Audio, Want::Audio),
        (Wish::KeepHere, Want::Keep),
        (
            Wish::Buttons(Buttons::Tracks),
            Want::Buttons(Buttons::Tracks),
        ),
    ] {
        let mut m = m.clone();
        assert_eq!(m.why(wish), None);
        assert_eq!(wants(&m.wish(5000, wish)), [("a".to_owned(), want)]);
    }
    assert_eq!(m.why(Wish::PauseAll), Some(Why::Quiet));
    assert!(m.wish(5000, Wish::PauseAll).asks.is_empty());
}

#[test]
fn media_ask_one() {
    let mut m = open(vec![told("a", "Gravel Road", true, 1000)], Some("a"));
    m.wish(2000, Wish::Next);
    assert_eq!(m.why(Wish::Previous), Some(Why::Busy(Doing::Turning(true))));
    assert!(m.wish(2000, Wish::Previous).asks.is_empty());
    assert!(m.wish(2000, Wish::KeepHere).asks.is_empty());
}

#[test]
fn thirty_seconds_on_can_be_pressed_again_at_once() {
    let mut m = open(vec![told("a", "Gravel Road", false, 1000)], Some("a"));
    m.wish(2000, Wish::Hop(30));
    // The second counts from where the first will lead.
    let turn = m.wish(2100, Wish::Hop(30));
    let go = Want::Go {
        to: 120_000,
        by: Some(30),
    };
    assert_eq!(wants(&turn), [("a".to_owned(), go)]);
    assert_eq!(m.figures(player(&m, "a")), Figures::Asked(120));
    // The answer to the first ends nothing.
    m.hear(
        2200,
        &News::Answer {
            ask: m.last_ask - 1,
            reply: Reply::Done,
        },
    );
    assert_eq!(m.figures(player(&m, "a")), Figures::Asked(120));
}

#[test]
fn without_a_place_it_goes_by_steps() {
    let mut a = told("a", "Dune Radio", true, 1000);
    a.place = None;
    a.length = None;
    let mut m = open(vec![a], Some("a"));
    assert_eq!(m.why(Wish::Aim), Some(Why::NoLength));
    let first = m.wish(2000, Wish::Hop(-30));
    assert_eq!(wants(&first), [("a".to_owned(), Want::Step(-30))]);
    let second = m.wish(2100, Wish::Hop(-30));
    assert_eq!(wants(&second), [("a".to_owned(), Want::Step(-30))]);
    answer(&mut m, 2200, Reply::Done);
    let turn = m.pass(2200 + SHOW_MS);
    let stepped = Word::Stepped {
        name: text("Dune Radio"),
        by: -60,
    };
    assert_eq!(turn.says, Some(stepped));
}

// Pausing

#[test]
fn media_stop_only() {
    let mut m = open(
        vec![
            told("a", "Gravel Road", true, 1000),
            told("b", "Dune Radio", true, 1000),
            told("c", "The orchard", false, 1000),
        ],
        Some("a"),
    );
    assert_eq!(m.bottom(false, false).stop, Some(2));
    let turn = m.wish(2000, Wish::PauseAll);
    assert_eq!(wants(&turn).len(), 2);
    assert!(wants(&turn).iter().all(|(_, want)| *want == Want::Pause));
    // Pressed again, there is nothing left to pause.
    assert_eq!(m.why(Wish::PauseAll), Some(Why::Pausing));
    assert!(m.wish(2050, Wish::PauseAll).asks.is_empty());
}

#[test]
fn media_stop_next() {
    let a = |title, plays, seen| told("a", title, plays, seen);
    let mut m = open(vec![a("Gravel Road", true, 1000)], Some("a"));
    m.wish(2000, Wish::Next);
    for wish in [Wish::PlayOrPause, Wish::PauseAll] {
        let mut m = m.clone();
        assert_eq!(m.why(wish), None);
        assert!(m.wish(2100, wish).asks.is_empty());
        let turn = m.hear(2200, &news(vec![a("Dune Radio", true, 2200)], Some("a")));
        assert_eq!(wants(&turn), [("a".to_owned(), Want::Pause)]);
        // If it has stopped by itself, nothing is left to do.
        let mut m = m.clone();
        let turn = m.hear(2300, &news(vec![a("Dune Radio", false, 2300)], Some("a")));
        assert!(turn.asks.is_empty());
    }
}

#[test]
fn media_stop_truth() {
    let a = |plays, seen| told("a", "Gravel Road", plays, seen);
    let mut m = open(vec![a(true, 1000)], Some("a"));
    m.wish(2000, Wish::PlayOrPause);
    assert_eq!(m.stand(player(&m, "a")), Stand::Pausing);
    // The daemon has passed it on. That does not say that it is quiet.
    assert_eq!(answer(&mut m, 2100, Reply::Done).says, None);
    assert_eq!(m.stand(player(&m, "a")), Stand::Pausing);
    let turn = m.hear(2200, &news(vec![a(false, 2200)], Some("a")));
    let paused = Word::Paused {
        name: text("Gravel Road"),
        at: Some(60),
        still: None,
    };
    assert_eq!(turn.says, Some(paused));
    assert_eq!(m.stand(player(&m, "a")), Stand::Paused);
}

#[test]
fn what_the_player_refuses_is_said_and_changes_nothing() {
    let mut m = open(vec![told("a", "Gravel Road", true, 1000)], Some("a"));
    m.wish(2000, Wish::PlayOrPause);
    let turn = answer(&mut m, 2100, Reply::Refused);
    assert_eq!(turn.says, Some(Word::NotDone(text("A"))));
    assert_eq!(m.stand(player(&m, "a")), Stand::Plays);
}

#[test]
fn media_unsure_kept() {
    let a = |plays, seen| told("a", "Gravel Road", plays, seen);
    let mut m = open(
        vec![a(true, 1000), told("b", "Dune Radio", false, 1000)],
        Some("a"),
    );
    m.wish(2000, Wish::PlayOrPause);
    let turn = answer(&mut m, 4000, Reply::Unknown);
    let unsure = Word::NotSure {
        name: text("Gravel Road"),
        play: false,
    };
    assert_eq!(turn.says, Some(unsure));
    let bottom = Bottom {
        say: Say::MayPlay(id(&m, "a")),
        colour: Colour::Warn,
        stop: None,
        check: true,
    };
    assert_eq!(m.bottom(false, false), bottom);
    assert_eq!(m.main(), Main::PauseAgain);
    // Neither time nor a message with old news ends it.
    m.pass(90_000);
    m.hear(
        91_000,
        &news(
            vec![a(true, 1000), told("b", "Dune Radio", true, 91_000)],
            None,
        ),
    );
    assert_eq!(m.stand(player(&m, "a")), Stand::Doubted);
    // Asking does.
    let mut asked = m.clone();
    let turn = asked.wish(92_000, Wish::Check);
    assert_eq!(wants(&turn), [(String::new(), Want::Read)]);
    asked.hear(92_100, &news(vec![a(true, 92_100)], Some("a")));
    assert_eq!(asked.stand(player(&asked, "a")), Stand::Plays);
    assert!(answer(&mut asked, 92_200, Reply::Done).says.is_some());
    assert_eq!(asked.why(Wish::Check), Some(Why::NoDoubt));
    // And so does the message that it is paused.
    let turn = m.hear(92_000, &news(vec![a(false, 92_000)], Some("a")));
    assert_eq!(turn.says, Some(Word::IsPaused(text("Gravel Road"))));
    assert_eq!(m.stand(player(&m, "a")), Stand::Paused);
}

// Jumping

#[test]
fn media_jump_enter() {
    let mut m = open(vec![told("a", "Gravel Road", false, 1000)], Some("a"));
    assert!(m.wish(2000, Wish::Aim).asks.is_empty());
    m.aim_key(AimKey::By(5));
    m.aim_key(AimKey::Mark(true));
    m.aim_hand(true, false, 50, 0, 100);
    assert!(m.wish(2000, Wish::Hop(30)).asks.is_empty());
    assert_eq!(m.figures(player(&m, "a")), Figures::Aimed(130, Some(70)));
    assert_eq!(m.line(player(&m, "a")).mark, Mark::Aim(130));
    let mut dropped = m.clone();
    dropped.drop_aim();
    assert_eq!(
        dropped.figures(player(&dropped, "a")),
        Figures::Now(60, false)
    );
    let go = Want::Go {
        to: 130_000,
        by: Some(70),
    };
    assert_eq!(wants(&m.wish(2500, Wish::Jump)), [("a".to_owned(), go)]);
    assert_eq!(m.line(player(&m, "a")).mark, Mark::Asked(130));
    // Enter without having moved is no jump.
    let mut m = open(vec![told("a", "Gravel Road", false, 1000)], Some("a"));
    m.wish(2000, Wish::Aim);
    let turn = m.wish(2000, Wish::Jump);
    assert!(turn.asks.is_empty());
    assert_eq!(turn.says, Some(Word::Stays(Some(60))));
}

/// A place waits for its turn, but a pause that waits already is more important. Then the
/// place is not given up: it can be asked for when that is over.
#[test]
fn a_place_is_not_lost_behind_a_pause() {
    let mut m = open(vec![told("a", "Gravel Road", false, 1000)], Some("a"));
    m.wish(2000, Wish::Aim);
    m.aim_key(AimKey::By(5));
    m.wish(2000, Wish::PlayOrPause);
    assert_eq!(m.why(Wish::Jump), None, "it is next");
    m.wish(2000, Wish::PauseAll);
    let busy = m.why(Wish::Jump);
    assert!(matches!(busy, Some(Why::Busy(_))));
    let aim = m.aim;
    let turn = m.wish(2000, Wish::Jump);
    assert_eq!((turn.asks.len(), turn.says), (0, busy.map(Word::Why)));
    assert!(m.aim == aim && aim.is_some());
}

#[test]
fn media_jump_inside() {
    let mut m = open(vec![told("a", "Gravel Road", false, 1000)], Some("a"));
    m.wish(2000, Wish::Aim);
    for key in [
        AimKey::End,
        AimKey::By(30),
        AimKey::Mark(true),
        AimKey::By(i64::MAX),
    ] {
        m.aim_key(key);
        assert_eq!(m.aim.map(|a| a.to), Some(199));
    }
    m.aim_hand(true, false, 500, 0, 100);
    assert_eq!(m.aim.map(|a| a.to), Some(199));
    m.aim_key(AimKey::By(i64::MIN));
    assert_eq!(m.aim.map(|a| a.to), Some(0));
    m.aim_key(AimKey::Start);
    m.aim_key(AimKey::Mark(false));
    assert_eq!(m.aim.map(|a| a.to), Some(0));
}

#[test]
fn media_jump_piece() {
    let a = |title, seen| told("a", title, true, seen);
    let start = open(vec![a("Gravel Road", 1000)], Some("a"));
    let after = |now| news(vec![a("Paper Lanterns", now)], Some("a"));
    // While it is being chosen.
    let mut m = start.clone();
    m.wish(2000, Wish::Aim);
    m.aim_key(AimKey::End);
    let turn = m.hear(2100, &after(2100));
    assert_eq!(turn.says, Some(Word::Began(text("Paper Lanterns"))));
    assert_eq!(m.aim, None);
    assert_eq!(m.why(Wish::Jump), Some(Why::NoAim));
    // While it waits.
    let mut m = start.clone();
    m.wish(2000, Wish::KeepHere);
    m.wish(2000, Wish::Aim);
    m.aim_key(AimKey::End);
    assert!(m.wish(2050, Wish::Jump).asks.is_empty());
    m.hear(2100, &after(2100));
    assert!(answer(&mut m, 2200, Reply::Done).asks.is_empty());
    // While it is on its way.
    let mut m = start;
    m.wish(2000, Wish::Hop(30));
    let turn = m.hear(2100, &after(2100));
    assert_eq!(turn.says, Some(Word::Began(text("Paper Lanterns"))));
    assert_eq!(m.figures(player(&m, "a")), Figures::Now(60, true));
}

#[test]
fn a_jump_has_landed_when_the_player_tells_it_or_the_daemon_is_sure() {
    let tells = |place, seen| {
        let mut a = told("a", "Gravel Road", true, seen);
        a.place = Some(Spot { at: place, seen });
        news(vec![a], Some("a"))
    };
    let mut m = Model::new(RULES, true);
    m.hear(1000, &tells(60_000, 1000));
    m.wish(2000, Wish::Hop(30));
    // A place that was read before, or that is elsewhere, does not count.
    for (place, seen) in [(61_000, 1999), (62_000, 2050)] {
        m.hear(2100, &tells(place, seen));
        assert_eq!(m.figures(player(&m, "a")), Figures::Asked(91));
    }
    let mut told = m.clone();
    let turn = told.hear(2200, &tells(91_300, 2200));
    let landed = Word::At {
        name: text("Gravel Road"),
        at: 91,
    };
    assert_eq!(turn.says, Some(landed.clone()));
    // Some players do not tell that they jumped. A place that was read after the
    // jump is still the truth.
    let mut quiet = Model::new(RULES, true);
    quiet.hear(1000, &tells(60_000, 1000));
    quiet.wish(2000, Wish::Hop(30));
    answer(&mut quiet, 2300, Reply::Done);
    let turn = quiet.pass(2300 + SHOW_MS);
    assert_eq!(turn.says, Some(landed));
    assert_eq!(quiet.place(player(&quiet, "a")), Some(91_000));
}

#[test]
fn digits_make_a_time_from_its_end() {
    let mut typed = Typed::nothing();
    let mut seen = Vec::new();
    for digit in [2, 3, 0, 1] {
        typed = typed.and(digit, 200);
        seen.push(typed.seconds());
    }
    // 2:30 is in it; 23:01 is not, so the last digit begins anew.
    assert_eq!(seen, [2, 23, 150, 1]);
    let mut typed = Typed::nothing();
    for digit in [1, 0, 2, 0, 3] {
        typed = typed.and(digit, 9000);
    }
    assert_eq!(typed.seconds(), 3723);
    assert_eq!(typed.without_last().seconds(), 620);
    // Taking all back leads to where the player is.
    let mut m = open(vec![told("a", "Gravel Road", false, 1000)], Some("a"));
    m.wish(2000, Wish::Aim);
    m.aim_key(AimKey::Digit(5));
    m.aim_key(AimKey::Back);
    assert_eq!(m.aim.map(|a| a.to), Some(60));
}

#[test]
fn the_marks_are_at_even_times() {
    for (length, step) in [
        (0, 1),
        (6, 1),
        (30, 5),
        (200, 60),
        (264, 60),
        (1800, 300),
        (7200, 1800),
        (359_999, 28_800),
    ] {
        assert_eq!(step_of_marks(length), step, "{length} s");
    }
    assert_eq!(next_mark(61, 30, true), 90);
    assert_eq!(next_mark(61, 30, false), 60);
    assert_eq!(next_mark(60, 30, false), 30);
    assert_eq!(next_mark(0, 30, false), 0);
}

#[test]
fn a_hand_off_the_line_gives_the_mark_back() {
    let mut m = open(vec![told("a", "Gravel Road", false, 1000)], Some("a"));
    m.wish(2000, Wish::Aim);
    m.aim_hand(true, false, 10, 0, 100);
    m.aim_hand(false, true, 90, 0, 100);
    assert_eq!(m.aim.map(|a| (a.to, a.moved)), Some((60, false)));
    m.aim_hand(false, false, 90, 0, 100);
    m.aim_hand(true, false, 10, 0, 100);
    m.aim_hand(false, true, 10, 0, 100);
    assert_eq!(m.aim.map(|a| (a.to, a.moved)), Some((180, true)));
    // On a long piece a hand goes by five seconds.
    assert_eq!(under_the_hand(333, 0, 1000, 7200) % 5, 0);
    assert_eq!(under_the_hand(-5, 0, 1000, 7200), 0);
}

// The end of everything

#[test]
fn media_end_sure() {
    let start = open(
        vec![
            told("a", "Gravel Road", true, 1000),
            told("b", "Dune Radio", false, 1000),
        ],
        Some("a"),
    );
    for wish in wishes() {
        if matches!(wish, Wish::Read) {
            continue;
        }
        let mut m = start.clone();
        m.wish(2000, wish);
        if let Some(due) = m.due() {
            assert!(due <= 2000 + ANSWER_MS);
        }
        let turn = m.pass(2000 + ANSWER_MS);
        assert_eq!(m.errand, None, "{wish:?}");
        assert!(turn.asks.is_empty());
    }
    let mut m = start;
    assert_eq!(
        wants(&m.wish(2000, Wish::Read)),
        [(String::new(), Want::Read)]
    );
    assert_eq!(m.why(Wish::Read), Some(Why::Reading));
    assert_eq!(m.pass(12_000).says, Some(Word::NoAnswer));
    assert_eq!(m.why(Wish::Read), None);
}

#[test]
fn media_guard() {
    let a = |plays, seen| told("a", "Gravel Road", plays, seen);
    let mut m = open(vec![a(true, 1000)], Some("a"));
    let turn = m.hear(5000, &news(vec![a(false, 5000)], Some("a")));
    assert_eq!(turn.says, Some(Word::PausedElsewhere(text("Gravel Road"))));
    // The press was meant to pause it.
    let mut quick = m.clone();
    let turn = quick.wish(5300, Wish::PlayOrPause);
    assert_eq!(turn.says, Some(Word::Why(Why::JustPaused)));
    assert!(turn.asks.is_empty());
    // The next one is meant.
    assert_eq!(quick.wish(5400, Wish::PlayOrPause).asks.len(), 1);
    assert_eq!(m.wish(5700, Wish::PlayOrPause).asks.len(), 1);

    // What the panel did itself needs no guard.
    let mut m = open(vec![a(true, 1000)], Some("a"));
    m.wish(2000, Wish::PlayOrPause);
    m.hear(2100, &news(vec![a(false, 2100)], Some("a")));
    assert_eq!(m.wish(2200, Wish::PlayOrPause).asks.len(), 1);
}

#[test]
fn media_guard_of_the_bar() {
    let both = |bar| {
        news(
            vec![
                told("a", "Gravel Road", true, 1000),
                told("b", "Dune Radio", true, 1000),
            ],
            Some(bar),
        )
    };
    let mut m = Model::new(RULES, true);
    m.hear(1000, &both("a"));
    m.hear(5000, &both("b"));
    let took = Word::Why(Why::JustTook(id(&m, "b")));
    assert_eq!(m.wish(5100, Wish::FollowOrNot).says, Some(took));
    let turn = m.wish(5200, Wish::FollowOrNot);
    assert_eq!(wants(&turn), [("b".to_owned(), Want::Keep)]);
}

// Short sounds, and the rest

#[test]
fn a_short_sound_is_of_unknown_kind_and_short() {
    let mut m = open(
        vec![
            chime("a", false, 1000),
            told("b", "Gravel Road", false, 1000),
        ],
        Some("b"),
    );
    assert!(m.is_short(player(&m, "a")));
    // It stands after the others.
    assert_eq!(titles(&m), [text("Gravel Road"), text("New message")]);
    m.choose(id(&m, "a"));
    assert_eq!(m.bottom(false, false).say, Say::Rest(Rest::Short));
    m.hear(
        2000,
        &News::Rules(Rules {
            short_on_bar: false,
            short_s: 1,
        }),
    );
    assert!(!m.is_short(player(&m, "a")));
}

#[test]
fn the_rules_hold_once_the_daemon_has_taken_them() {
    let mut m = open(vec![told("a", "Gravel Road", false, 1000)], None);
    let turn = m.wish(2000, Wish::ShortUpTo(500));
    let rules = Rules {
        short_on_bar: false,
        short_s: 60,
    };
    assert_eq!(wants(&turn), [(String::new(), Want::Rules(rules))]);
    assert_eq!(m.rules, RULES);
    answer(&mut m, 2100, Reply::Refused);
    assert_eq!(m.rules, RULES);
    m.wish(2000, Wish::ShortUpTo(500));
    assert_eq!(
        answer(&mut m, 2300, Reply::Done).says,
        Some(Word::RulesAre(rules))
    );
    assert_eq!(m.rules, rules);
}

#[test]
fn the_side_buttons_go_by_the_kind() {
    for (kind, seconds) in [
        (Kind::Music, false),
        (Kind::Podcast, true),
        (Kind::Book, true),
        (Kind::Film, true),
        (Kind::Unknown, true),
    ] {
        assert_eq!(by_seconds(Buttons::Automatic, kind), seconds);
        assert!(!by_seconds(Buttons::Tracks, kind));
        assert!(by_seconds(Buttons::Seconds, kind));
    }
    let m = open(vec![told("a", "Gravel Road", true, 1000)], Some("a"));
    let keys = m.keys().expect("the bar has one");
    assert!(keys.pauses && !keys.seconds && keys.middle);
}

#[test]
fn without_the_daemon_only_reading_again_is_offered() {
    let mut m = open(vec![told("a", "Gravel Road", true, 1000)], Some("a"));
    m.wish(2000, Wish::Next);
    assert_eq!(m.hear(2100, &News::Down).says, Some(Word::Gone));
    assert_eq!(m.stage(), Stage::Down);
    assert_eq!(m.errand, None);
    for wish in wishes() {
        match wish {
            Wish::Read | Wish::ShowShort(_) => assert_eq!(m.why(wish), None),
            _ => assert_eq!(m.why(wish), Some(Why::Down), "{wish:?}"),
        }
    }
    assert_eq!(m.bottom(false, false).say, Say::Down);
    m.wish(3000, Wish::Read);
    assert_eq!(m.bottom(false, false).say, Say::Reading);
    let back = m.hear(
        3100,
        &news(vec![told("a", "Gravel Road", true, 3100)], Some("a")),
    );
    assert_eq!(back.says, Some(Word::Back));
    assert_eq!(answer(&mut m, 3200, Reply::Done).says, None);
    assert_eq!(m.service, Service::Well);
}

#[test]
fn the_line_says_who_else_plays() {
    let mut m = open(
        vec![
            told("a", "Gravel Road", true, 1000),
            told("b", "Dune Radio", true, 1000),
            told("c", "The orchard", false, 1000),
        ],
        Some("a"),
    );
    m.choose(id(&m, "c"));
    let first = m.players[0].id;
    let bottom = m.bottom(false, false);
    assert_eq!(bottom.say, Say::Others(first, 2, false));
    assert_eq!(bottom.stop, Some(2));
    m.choose(id(&m, "a"));
    assert_eq!(
        m.bottom(false, false).say,
        Say::Others(id(&m, "b"), 1, true)
    );
    // The chosen one alone: Enter does the same as Alt X.
    let one: Vec<Told> = vec![told("a", "Gravel Road", true, 1000)];
    let m = open(one, Some("a"));
    assert_eq!(m.bottom(false, false).stop, None);
    assert_eq!(m.bottom(false, true).stop, Some(1));
    assert_eq!(m.bottom(true, false).say, Say::Rest(Rest::By(id(&m, "a"))));
    assert_eq!(m.bottom(false, false).say, Say::Rest(Rest::HasBar));
}
