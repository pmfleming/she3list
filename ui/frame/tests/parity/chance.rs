//! Hands that do not know what they do. Every run is the same: the seed is the
//! number of the round.

use crate::desk::Desk;
use crate::garden::{COMMANDS, FIELDS, ROWS, TABS};

/// A small generator of numbers, good enough to pick a step.
struct Chance(u64);

impl Chance {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % limit
    }

    fn of<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.below(list.len())]
    }
}

const KEYS: &[&str] = &[
    "Up",
    "Down",
    "Down",
    "Left",
    "Right",
    "Right",
    "Tab",
    "Tab",
    "Shift+Tab",
    "Enter",
    "Enter",
    "Enter",
    "Escape",
    "Space",
    "Backspace",
    "Home",
    "End",
    "1",
    "7",
    "l",
    "a",
    "Alt+d",
    "Alt+x",
    "Alt+c",
    "Alt+w",
    "Alt+b",
    "Alt+z",
    "Alt+r",
    "Alt+Enter",
    "Ctrl+Tab",
    "Ctrl+a",
    "F1",
    "F5",
    "Shift+Left",
    "Shift+Right",
    "Delete",
    "PageDown",
];

/// Something the hand can do now, or a key.
fn step(chance: &mut Chance, desk: &mut Desk) -> String {
    match chance.below(20) {
        0..=9 => chance.of(KEYS).to_owned(),
        10 => format!("wait:{}", [60, 300, 500, 1200, 2700][chance.below(5)]),
        11 => {
            let row = chance.of(&ROWS);
            if desk.has_row(row) {
                format!("row:{row}")
            } else {
                "Up".to_owned()
            }
        }
        12 | 13 => {
            let name = chance.of(&COMMANDS).to_owned();
            pressed(desk, name)
        }
        14 => {
            let name = format!("tab/{}", chance.of(&TABS));
            pressed(desk, name)
        }
        15 => {
            let name = chance.of(&COMMANDS).to_owned();
            if desk.is_there(&name) {
                format!("point:{name}")
            } else {
                "away".to_owned()
            }
        }
        16 => {
            // The hand on a line, on its way, and gone.
            let name = chance.of(&["level", "span"]);
            if !desk.is_there(&format!("{name}/")) {
                return "Down".to_owned();
            }
            let mut steps = Vec::new();
            steps.push(format!("drag:{name}/{}", chance.below(200)));
            for _ in 0..chance.below(4) {
                let (x, away) = (chance.below(260), chance.below(100));
                steps.push(format!("drag:{name}/{x}/{away}"));
            }
            if chance.below(4) == 0 {
                steps.insert(1, "Escape".to_owned());
            }
            steps.push("drop".to_owned());
            steps.join(" ")
        }
        _ => {
            let field = chance.of(&FIELDS).to_owned();
            let spot = chance.of(&["", "", "+", "-", "1", "2", "3", ".0", ".4"]);
            pressed(desk, format!("{field}/{spot}"))
        }
    }
}

fn pressed(desk: &mut Desk, name: String) -> String {
    if desk.is_there(&name) {
        format!("click:{name}")
    } else {
        "Tab".to_owned()
    }
}

fn play(rounds: std::ops::Range<u64>) {
    const STATES: &[&str] = &[
        "main", "main", "shut", "prefs", "many", "form", "broken", "old", "off", "empty", "solo",
        "count",
    ];
    for round in rounds {
        let mut chance = Chance(round.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let state = chance.of(STATES);
        let mut desk = Desk::open(state);
        let mut done = Vec::new();
        for _ in 0..40 {
            let next = step(&mut chance, &mut desk);
            desk.run(&next);
            done.push(next);
            assert!(
                desk.wrong.is_empty(),
                "round {round}, {state}: {}\n{}",
                done.join(" "),
                desk.wrong.join("\n")
            );
        }
    }
}

// In four parts, so that they run beside each other.

#[test]
fn chance_1() {
    play(0..100);
}

#[test]
fn chance_2() {
    play(100..200);
}

#[test]
fn chance_3() {
    play(200..300);
}

#[test]
fn chance_4() {
    play(300..400);
}
