//! The small parts on their own, at their edges. The expected numbers are
//! worked out by hand from the rules in ENGINE.md, not read off the crate.

mod garden;

use garden::Desk;
use kit_core::core::field::{
    Control, FieldKey, Mark, Took, moved_pair, shorter_number, typed_number,
};
use kit_core::core::find::{Row, rank, score};
use kit_core::core::fit::{Part, SIZES, ways};
use kit_core::core::ids::{RowId, StateId};
use kit_core::core::layout::{
    LIST_WIDTH, OPEN_WIDTH, ScrollMark, centred, kept_in_view, scale, scroll_mark, width,
};
use kit_core::core::memory::Owner;
use kit_core::core::ruler::{PERCENT, Point, Stop, clamp, even, nearest, place};
use kit_core::core::view::Shape;
use kit_core::desk::words::{letters, string};

const EVEN: [Stop; 2] = [
    Stop {
        value: 0,
        percent: 0,
    },
    Stop {
        value: 100,
        percent: 100,
    },
];
/// Half of the line for the first tenth of the values.
const UNEVEN: [Stop; 3] = [
    Stop {
        value: 0,
        percent: 0,
    },
    Stop {
        value: 10,
        percent: 50,
    },
    Stop {
        value: 100,
        percent: 100,
    },
];

fn point(x: i32, width: u32) -> Point {
    Point { x, width }
}

#[test]
fn a_pair_keeps_its_distance() {
    let move_to = |pair, mark, to| moved_pair(pair, mark, to, (0, 100), 5);
    // Far apart: only the held mark moves.
    assert_eq!(move_to((20, 80), Mark::Lower, 30), (30, 80));
    assert_eq!(move_to((20, 80), Mark::Upper, 70), (20, 70));
    // Exactly the distance: nothing is pushed yet.
    assert_eq!(move_to((20, 80), Mark::Lower, 75), (75, 80));
    assert_eq!(move_to((20, 80), Mark::Upper, 25), (20, 25));
    // One more: the other mark is pushed.
    assert_eq!(move_to((20, 80), Mark::Lower, 76), (76, 81));
    assert_eq!(move_to((20, 80), Mark::Upper, 24), (19, 24));
    // At the ends the held mark stops, so that the other still has its place.
    assert_eq!(move_to((20, 80), Mark::Lower, 99), (95, 100));
    assert_eq!(move_to((20, 80), Mark::Upper, 1), (0, 5));
    assert_eq!(move_to((20, 80), Mark::Lower, -9), (0, 80));
    assert_eq!(move_to((20, 80), Mark::Upper, 900), (20, 100));
}

#[test]
fn a_pair_pushes_by_key_too() {
    let mut desk = Desk::open("main");
    desk.run("tab:two edit:span");
    // 75-80, the upper mark is held, the distance is 5.
    for (step, now) in [
        ("Right", "75-81"),
        ("Left Left", "74-79"),
        ("Down Shift+Right", "79-84"),
        ("Shift+Left", "74-84"),
        ("Up Shift+Left Shift+Left", "69-74"),
    ] {
        desk.run(step);
        assert_eq!(desk.value("span"), now, "after {step}");
    }
}

#[test]
fn a_pull_away_counts_past_sixty_pixels() {
    // The line is 200 long, so x = 160 is 80 percent. The value was 40.
    for (beyond, shown, state) in [("0", "80", "80"), ("60", "80", "80"), ("61", "40", "40")] {
        let mut desk = Desk::open("main");
        desk.run(&format!("drag:level/160/{beyond}"));
        assert_eq!(desk.value("level"), shown, "{beyond} px away");
        desk.run("drop");
        assert_eq!(desk.value("level"), state, "let go {beyond} px away");
        assert!(desk.engine.edit().is_none());
    }
    // Pulled back, it follows the hand again.
    let mut desk = Desk::open("main");
    desk.run("drag:level/160 drag:level/160/61 drag:level/100/60 drop");
    assert_eq!(desk.value("level"), "50");
}

#[test]
fn numbers_are_typed_digit_by_digit() {
    // (old, is the next digit the first, digit, new)
    for (old, fresh, digit, new) in [
        (Some(15), true, 7, 7),
        (Some(15), false, 7, 157),
        (None, false, 7, 7),
        (Some(0), false, 7, 7),
        (Some(999), false, 9, 9999),
        (Some(1234), false, 5, 1234),
        (Some(-1), false, 2, -12),
        (Some(-99), false, 9, -999),
        (Some(-123), false, 4, -123),
        (Some(i64::MAX), false, 9, 9223),
        (Some(i64::MIN), false, 9, -922),
    ] {
        assert_eq!(typed_number(old, fresh, digit), new, "{old:?} and {digit}");
    }
    assert_eq!(shorter_number(Some(157)), Some(15));
    assert_eq!(shorter_number(Some(10)), Some(1));
    assert_eq!(shorter_number(Some(9)), None);
    assert_eq!(shorter_number(Some(-12)), Some(-1));
    assert_eq!(shorter_number(Some(-1)), None);
    assert_eq!(shorter_number(None), None);
}

/// Presses keys in an address and tells the parts and the held one.
fn address(keys: &str) -> (Vec<Option<u32>>, u32, bool) {
    let mut c = Control::Address {
        parts: [Some(192), Some(0), Some(2), Some(7), Some(24)],
        held: 0,
        moved_on: false,
    };
    let mut fresh = true;
    for k in keys.chars() {
        let key = match k {
            '0'..='9' => FieldKey::Digit(k as u32 - 48),
            '.' => FieldKey::Dot,
            '/' => FieldKey::Slash,
            '<' => FieldKey::Left,
            '>' => FieldKey::Right,
            '^' => FieldKey::Up,
            'v' => FieldKey::Down,
            'b' => FieldKey::Backspace,
            _ => FieldKey::Home,
        };
        let took = c.key(key, false, &mut fresh);
        assert_eq!(took == Took::Nothing, k == 'h', "{k} in {keys}");
    }
    let (held, wrong) = (c.held(), c.wrong());
    match c {
        Control::Address { parts, .. } => (parts.to_vec(), held, wrong),
        _ => unreachable!(),
    }
}

#[test]
fn an_address_is_typed_part_by_part() {
    let all = |a, b, c, d, e| vec![Some(a), Some(b), Some(c), Some(d), Some(e)];
    // Three digits lead on, and one separator after them is swallowed.
    assert_eq!(address("203"), (all(203, 0, 2, 7, 24), 1, false));
    assert_eq!(address("203.9"), (all(203, 9, 2, 7, 24), 1, false));
    assert_eq!(address("203..9"), (all(203, 0, 9, 7, 24), 2, false));
    // Two digits do not.
    assert_eq!(address("10.9"), (all(10, 9, 2, 7, 24), 1, false));
    // The slash leads to the prefix length from anywhere.
    assert_eq!(address("10/16"), (all(10, 0, 2, 7, 16), 4, false));
    assert_eq!(address("/33"), (all(192, 0, 2, 7, 33), 4, true));
    assert_eq!(address("256"), (all(256, 0, 2, 7, 24), 1, true));
    // The arrows stay inside the limits and inside the address.
    assert_eq!(address("<v"), (all(191, 0, 2, 7, 24), 0, false));
    assert_eq!(address(">v^^"), (all(192, 2, 2, 7, 24), 1, false));
    assert_eq!(address("/>^^^^^^^^^"), (all(192, 0, 2, 7, 32), 4, false));
    // Backspace takes a digit; in an empty part it goes back.
    let (parts, held, wrong) = address("bbb");
    assert_eq!((parts[0], held, wrong), (None, 0, true));
    let (parts, held, _) = address(">bb");
    assert_eq!((parts[1], held), (None, 0));
    assert_eq!(address("h").1, 0);
}

#[test]
fn rulers_place_and_find_values() {
    let percent = |n: i128| n * PERCENT;
    assert_eq!(place(&EVEN, 30), percent(30));
    assert_eq!(place(&UNEVEN, 5), percent(25));
    assert_eq!(place(&UNEVEN, 10), percent(50));
    assert_eq!(place(&UNEVEN, 55), percent(75));
    // Beyond the last stop the last piece goes on.
    assert_eq!(place(&UNEVEN, 109), percent(105));
    assert_eq!(place(&UNEVEN[..1], 7), 0);
    assert_eq!(place(&[], 7), 0);

    assert_eq!(nearest(&UNEVEN, point(50, 200), 0, 100, 1), 5);
    assert_eq!(nearest(&UNEVEN, point(150, 200), 0, 100, 1), 55);
    assert_eq!(nearest(&UNEVEN, point(149, 200), 0, 100, 10), 50);
    // Half way between 0 and 10, the smaller one.
    assert_eq!(nearest(&EVEN, point(10, 200), 0, 100, 10), 0);
    assert_eq!(nearest(&EVEN, point(11, 200), 0, 100, 10), 10);
    assert_eq!(nearest(&EVEN, point(-40, 200), 20, 80, 1), 20);
    assert_eq!(nearest(&EVEN, point(400, 200), 20, 80, 1), 80);

    // The even ruler rounds halves up.
    assert_eq!(even(point(100, 200), 0, 100, 5), 50);
    assert_eq!(even(point(4, 200), 0, 100, 5), 0);
    assert_eq!(even(point(5, 200), 0, 100, 5), 5);
    assert_eq!(even(point(100, 200), 10, 30, 1), 20);
    assert_eq!(even(point(50, 0), 10, 30, 1), 10);
    assert_eq!(point(100, 200).share(32), 16);
    assert_eq!(point(900, 200).share(32), 32);
    assert_eq!(point(-1, 200).share(32), 0);

    assert_eq!(clamp(5, 0, 10), 5);
    assert_eq!(clamp(-5, 0, 10), 0);
    assert_eq!(clamp(50, 0, 10), 10);
    assert_eq!(clamp(5, 10, 0), 10);
}

#[test]
fn rulers_bear_any_number() {
    let ends = [i64::MIN, -1, 0, 1, i64::MAX];
    for v in ends {
        for to in ends {
            for p in [i32::MIN, 0, i32::MAX] {
                let stops = [
                    Stop {
                        value: v,
                        percent: p,
                    },
                    Stop {
                        value: to,
                        percent: i32::MAX,
                    },
                ];
                place(&stops, v);
                place(&stops, to);
                // `nearest` looks at each value, so its range must be short.
                let near = v.saturating_add(3);
                let got = nearest(&stops, point(p, u32::MAX), v, near, to);
                assert!(got >= v && got <= near);
                let (low, high) = if v < to { (v, to) } else { (to, v) };
                assert!(even(point(p, u32::MAX), low, high, v) >= low);
            }
        }
    }
}

#[test]
fn panels_and_lists_have_their_sizes() {
    assert_eq!(width(Shape::Alone, false), LIST_WIDTH);
    assert_eq!(width(Shape::Wide, true), OPEN_WIDTH);
    for shape in [Shape::Open, Shape::Narrow] {
        assert_eq!(width(shape, true), LIST_WIDTH);
        assert_eq!(width(shape, false), OPEN_WIDTH);
    }
    assert_eq!(scale(1040, 520), (520, 1040));
    assert_eq!(scale(1040, 1040), (1, 1));
    assert_eq!(scale(1040, 0), (1, 1));

    // Two pixels too many are no reason to scroll.
    assert_eq!(scroll_mark(400, 402, 0), None);
    assert!(scroll_mark(400, 403, 0).is_some());
    assert_eq!(scroll_mark(0, 900, 0), None);
    // 392 px of track, half of the content in sight.
    let mark = |top, length| Some(ScrollMark { top, length });
    assert_eq!(scroll_mark(400, 800, 0), mark(4, 196));
    assert_eq!(scroll_mark(400, 800, 200), mark(102, 196));
    assert_eq!(scroll_mark(400, 800, 400), mark(200, 196));
    assert_eq!(scroll_mark(400, 800, 9999), mark(200, 196));
    // Never shorter than 24.
    assert_eq!(scroll_mark(400, 400_000, 0), mark(4, 24));

    // Ten lines in a window of four: the choice in the middle, or at the end.
    assert_eq!(centred(180, 36, 144, 360), 126);
    assert_eq!(centred(0, 36, 144, 360), 0);
    assert_eq!(centred(324, 36, 144, 360), 216);
    // When the choice moves, only as far as needed.
    assert_eq!(kept_in_view(72, 144, 36), 36);
    assert_eq!(kept_in_view(36, 144, 36), 32);
    assert_eq!(kept_in_view(180, 144, 36), 72);
    assert_eq!(kept_in_view(0, 144, 36), 0);
}

fn said(parts: &[(&str, bool)], name: &str) -> Vec<(String, usize, bool)> {
    let parts: Vec<Part> = parts
        .iter()
        .map(|(t, least)| Part {
            text: letters(t),
            least: *least,
        })
        .collect();
    ways(&parts, &letters(name))
        .iter()
        .map(|w| {
            let size = SIZES.iter().position(|s| *s == w.size).unwrap();
            (string(&w.text), size, w.tight)
        })
        .collect()
}

#[test]
fn a_sentence_gets_shorter_step_by_step() {
    let ways = said(
        &[("Long pump", false), ("Runs", false), ("Old", true)],
        "Long pump",
    );
    let whole = "Long pump · Runs · Old";
    // Whole in all six sizes, then without the hint beside it.
    for i in 0..12 {
        assert_eq!(ways[i], (whole.to_string(), i % 6, i >= 6), "way {i}");
    }
    // Then the last part goes; the name keeps one part beside it.
    for i in 12..18 {
        assert_eq!(ways[i], ("Long pump · Runs".to_string(), i % 6, true));
    }
    // Then the end of the name: nine letters are too few for the first two
    // small sizes, in the last one two letters must stay.
    assert_eq!(ways[18], ("Long pum… · Runs".to_string(), 5, true));
    assert_eq!(ways[24], ("Lo… · Runs".to_string(), 5, true));
    assert_eq!(ways[25], ("Long pump".to_string(), 0, true));
    // The spaces before the dots go.
    assert!(ways.iter().any(|w| w.0 == "Long… · Runs"));
    assert!(ways.iter().all(|w| !w.0.contains(" …")));
}

#[test]
fn there_is_always_a_way_to_write_it() {
    assert_eq!(said(&[], "").len(), 12);
    let long = "a".repeat(40);
    let ways = said(&[(&long, false)], "");
    // At last the middle: 39 letters and so on down to 9, 55 in a hundred of
    // them before the dots.
    let last = ways.last().unwrap();
    assert_eq!(last.0, format!("{}…{}", "a".repeat(5), "a".repeat(4)));
    let lengths: Vec<usize> = ways.iter().map(|w| w.0.chars().count()).collect();
    assert!(lengths.windows(2).all(|w| w[1] <= w[0]));
}

#[test]
fn saves_go_one_after_another() {
    let mut desk = Desk::with("main", true);
    let waits = |desk: &Desk, name: &str| {
        let f = desk
            .engine
            .view()
            .fields
            .iter()
            .find(|f| f.id == garden::field(name));
        let f = f.unwrap();
        (f.saving, f.waits)
    };
    // The first is on its way for 450 ms; the second begins only then.
    desk.run("edit:level Right Enter edit:idle Up Enter");
    assert_eq!(waits(&desk, "level"), (true, false));
    assert_eq!(waits(&desk, "idle"), (true, true));
    desk.run("wait:449");
    assert_eq!(waits(&desk, "level"), (true, false));
    assert_eq!(waits(&desk, "idle"), (true, true));
    desk.run("wait:1");
    assert_eq!(waits(&desk, "level"), (false, false));
    assert_eq!(waits(&desk, "idle"), (true, false));
    desk.run("wait:449");
    assert_eq!(waits(&desk, "idle"), (true, false));
    desk.run("wait:1");
    assert_eq!(waits(&desk, "idle"), (false, false));
    // Any other service takes them together.
    let mut two = Desk::open("main");
    two.run("edit:level Right Enter edit:idle Up Enter");
    assert_eq!(waits(&two, "idle"), (true, false));
    two.run("wait:450");
    assert_eq!(waits(&two, "idle"), (false, false));
    assert_eq!(
        (desk.value("level"), desk.value("idle")),
        ("45".into(), "16".into())
    );
}

#[test]
fn owners_are_told_apart() {
    let owners = [
        Owner::Settings,
        Owner::Question(StateId(1)),
        Owner::Question(StateId(2)),
        Owner::Row(None),
        Owner::Row(Some(RowId(1))),
        Owner::Row(Some(RowId(2))),
        Owner::Thing(1),
        Owner::Thing(2),
    ];
    for (i, a) in owners.iter().enumerate() {
        for (j, b) in owners.iter().enumerate() {
            assert_eq!(a == b, i == j, "{a:?} and {b:?}");
        }
    }
}

#[test]
fn a_search_ranks_names() {
    let at = |name: &str, whole: &str, word: &str| {
        score(&letters(name), &letters(whole), &letters(word))
    };
    assert_eq!(at("fan", "fan", "fan"), 0);
    assert_eq!(at("fan two", "fan", "fan"), 1);
    assert_eq!(at("old fan", "fan", "fan"), 2);
    assert_eq!(at("old-fan", "fan", "fan"), 2);
    assert_eq!(at("infant", "fan", "fan"), 3);
    assert_eq!(at("2fan", "fan", "fan"), 3);
    assert_eq!(at("lamp", "fan", "fan"), 4);

    let row = |i: usize, name: &str, quiet| Row {
        id: RowId(i as u32),
        name: letters(name),
        text: letters(name),
        words: vec![],
        kinds: vec![],
        quiet,
        helper: false,
        allowed: true,
        leads_to: None,
        enter: None,
        heading: 0,
        place: i,
        hidden: false,
    };
    let mut rows = vec![
        row(0, "fan", true),
        row(1, "infant", false),
        row(2, "old fan", false),
        row(3, "new fan", false),
        row(4, "fan", false),
    ];
    let order = |rows: &[Row]| rows.iter().map(|r| r.id.0).collect::<Vec<_>>();
    rank(&mut rows, &[letters("fan")]);
    // A quiet row comes last, however well it matches; equals keep their order.
    assert_eq!(order(&rows), [4, 2, 3, 1, 0]);
    // Without a search the panel's order comes back.
    rank(&mut rows, &[]);
    assert_eq!(order(&rows), [0, 1, 2, 3, 4]);
}
