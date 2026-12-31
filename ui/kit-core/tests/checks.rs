//! The original's own checks of its engine, on a panel that does not exist.
//!
//! The number names the check in the design: "4.37" is the 37th that
//! `rounds/00-frame/test4.js` prints, without its 76 checks of pictures; the
//! others are counted as printed. `P` is `rounds/20-pass/press2.js`. A row
//! opens the panel in a state, takes some steps, and then looks at facts. The
//! small language of both is in `garden/mod.rs`.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod garden;
use garden::Desk;

type Check = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

/// Runs a table. All rows are tried before it fails.
fn all(table: &[Check]) {
    let mut wrong = vec![];
    for (number, state, steps) in table {
        let mut desk = Desk::open(state);
        for (step, facts) in *steps {
            desk.run(step);
            for w in desk.wrong(facts) {
                wrong.push(format!("{number}, after \"{step}\" in {state}: {w}"));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn keys_and_commands() {
    all(&[
        (
            "1.2 1.3",
            "shut",
            &[
                ("Alt+x", "state=shut; shut=false; bar=Pick several: Alt X"),
                ("Alt+x", "state=many"),
            ],
        ),
        (
            "1.34 1.35 1.36",
            "down",
            &[
                ("Alt+w", "state=down; bar=The service has stopped"),
                ("F5", "state=down; bar=The service has stopped"),
                ("Alt+r", "state=loading"),
            ],
        ),
        ("1.45", "main", &[("F1", "state=prefs; tab=messages")]),
        ("1.48", "off", &[("Enter", "state=main")]),
        ("1.51", "off", &[("fold Enter", "state=main")]),
        ("1.54", "down", &[("Enter", "state=loading")]),
        ("1.57", "down", &[("fold Enter", "state=loading")]),
        ("1.60", "empty", &[("Enter", "state=loading")]),
        ("1.63", "empty", &[("fold Enter", "state=loading")]),
        ("1.66", "none", &[("Enter", "state=loading")]),
        ("1.69", "none", &[("fold Enter", "state=loading")]),
        (
            "1.71",
            "main",
            &[("row:lamp Left Alt+n", "shut=true; bar=Rung")],
        ),
        (
            "1.74",
            "main",
            &[("tab:info Tab", "bar=Nothing to change here")],
        ),
        (
            "2.21",
            "main",
            &[("row:mist Enter", "bar=Empty the mist first; row=mist")],
        ),
        (
            "2.36 2.37",
            "off",
            &[
                ("Alt+o", "bar=All is off; rest=All is off"),
                ("Ctrl+Tab", "bar=All is off"),
            ],
        ),
        (
            "2.38 2.39",
            "down",
            &[
                (
                    "Alt+o",
                    "bar=The service has stopped; rest=The service has stopped",
                ),
                ("Ctrl+Tab", "bar=The service has stopped"),
            ],
        ),
        (
            "2.40 2.41",
            "empty",
            &[
                ("Alt+o", "bar=No thing yet; rest=No thing yet"),
                ("Ctrl+Tab", "bar=No thing yet"),
            ],
        ),
        (
            "2.42 2.43",
            "loading",
            &[
                (
                    "Alt+o",
                    "bar=Still looking for things; rest=Looking for things",
                ),
                ("Ctrl+Tab", "bar=Still looking for things"),
            ],
        ),
        ("2.45", "many", &[("Ctrl+Tab", "bar=Pick one thing")]),
        ("2.46", "shut", &[("Alt+c", "shut=true; bar=Watered")]),
        (
            "2.47",
            "main",
            &[("row:mist Left Alt+o", "bar=It makes no sound")],
        ),
        (
            "3.14",
            "main",
            &[("row:mist Alt+o", "bar=It makes no sound; state=main")],
        ),
        (
            "3.15",
            "main",
            &[("row:mist Alt+c", "bar=Empty the mist first")],
        ),
        ("3.23", "shut", &[("Alt+m", "shut=true; bar=Fan rests")]),
        (
            "3.24",
            "loading",
            &[("F5", "state=loading; bar=Still looking")],
        ),
        ("3.25", "shut", &[("Ctrl+Tab", "shut=false; bar=One")]),
        (
            "3.35 3.36",
            "main",
            &[
                ("F5 Alt+w", "state=off; bar=All is off; turns=false"),
                ("wait:2700", "bar=All is off; look=asleep"),
            ],
        ),
        ("4.32", "empty", &[("F5", "state=loading")]),
        (
            "5.97",
            "many",
            &[("Left Ctrl+a", "shut=false; bar=Pick all: Ctrl A; picks=3")],
        ),
    ]);
}

#[test]
fn questions() {
    all(&[
        (
            "1.9 1.10 1.11",
            "form",
            &[
                ("type:4829 Tab Tab", "at=trust; code=4829; trust=on"),
                ("Space", "trust=off; state=form"),
                ("Enter", "state=main"),
            ],
        ),
        (
            "1.12 1.13 1.14 1.15",
            "main",
            &[
                ("Enter Alt+d", "bar=Fan cannot come back"),
                ("wait:1500", "bar=Fan cannot come back"),
                ("point:no", "bar=Fan cannot come back"),
                ("Escape", "state=main"),
            ],
        ),
        (
            "1.15",
            "count",
            &[("Escape wait:20", "bar=All is as before")],
        ),
        (
            "1.16 1.17 1.18",
            "main",
            &[
                ("row:lamp Left", "shut=true"),
                ("show:form", "shut=false"),
                ("Escape", "shut=true; at=list"),
            ],
        ),
        (
            "1.19 1.20",
            "main",
            &[
                ("Up type:la caret:1-1 Alt+d", "state=ask"),
                ("Escape", "at=search; text=la; caret=1-1"),
            ],
        ),
        (
            "1.21",
            "main",
            &[("Tab Tab", "at=level"), ("Alt+d Escape", "at=level")],
        ),
        (
            "2.1 2.2 2.3",
            "main",
            &[
                ("edit:name text:Desk_f caret:2-4 Alt+d", "state=ask"),
                ("Escape", "edit=true; at=name; text=Desk f; caret=2-4"),
                ("Escape", "edit=false; name=Fan"),
            ],
        ),
        (
            "2.4",
            "main",
            &[(
                "edit:name text:Desk_f Alt+d Enter",
                "state=main; edit=false; row=lamp; name=Lamp",
            )],
        ),
        (
            "2.48",
            "count",
            &[("Escape wait:20", "bar=All is as before; tone=ok")],
        ),
        (
            "3.1 3.2",
            "broken",
            &[
                (
                    "text:My_own_words caret:3-3 Alt+z edit:name text:My_own_words Alt+d",
                    "state=ask",
                ),
                ("Escape", "edit=true; text=My own words"),
            ],
        ),
        (
            "3.27 3.28",
            "shut",
            &[
                ("fold", "shut=true"),
                ("Right edit:goes Right Right Enter", "state=count"),
            ],
        ),
        (
            "3.29 3.30",
            "broken",
            &[("edit:goes Right Right Enter", "state=count")],
        ),
        (
            "3.31",
            "main",
            &[("edit:goes Right Right Enter", "state=count")],
        ),
        (
            "3.32",
            "old",
            &[("edit:goes Right Right Enter", "state=count")],
        ),
        (
            "3.37 3.38",
            "broken",
            &[
                ("Escape Escape", "at=list"),
                ("Alt+d Escape", "at=list; edit=false"),
            ],
        ),
        ("3.42", "form", &[("", "hints!=[EscDrops]")]),
        ("4.37", "main", &[("Alt+d Alt+Enter", "state=ask")]),
    ]);
}

#[test]
fn drafts_and_saves() {
    all(&[
        ("1.32", "broken", &[("Escape", "offer=true; failed=true")]),
        (
            "1.33 5.2",
            "broken",
            &[
                ("Escape Escape Alt+z", "failed=false; bar=Level unchanged"),
                ("row:lamp row:fan", "failed=false"),
            ],
        ),
        ("3.3", "broken", &[("Alt+z Alt+d Escape", "failed=false")]),
        (
            "5.3",
            "broken",
            &[("Escape Alt+r", "failed=false; level=70")],
        ),
        (
            "1.38 1.39 1.40",
            "main",
            &[
                (
                    "tab:two edit:span",
                    "bar=Upper mark 80%. ↑ ↓ takes the other; hints~UpDown; hints~LeftRight",
                ),
                ("Down", "bar=Lower mark 75%. ↑ ↓ takes the other"),
            ],
        ),
        (
            "5.31",
            "main",
            &[
                ("edit:level Home Enter", "level=0"),
                ("wait:460", "bar=Level Never"),
            ],
        ),
        (
            "5.29",
            "prefs",
            &[("Ctrl+Tab", "tab=more; at=keep; edit=false")],
        ),
        (
            "5.77 5.78",
            "broken",
            &[
                ("Escape Escape Alt+Enter", "state=prefs"),
                ("Escape", "failed=true; offer=true; tone=err"),
            ],
        ),
        (
            "P level",
            "main",
            &[(
                "click:mode/2 wait:80 click:mode/3 wait:1000",
                "mode=3; bar=Mode Calm",
            )],
        ),
        (
            "P switch",
            "main",
            &[
                ("click:auto/ wait:80", "auto=off"),
                ("click:auto/ wait:80", "auto=on"),
                ("wait:1000", "auto=on; bar=Auto on"),
            ],
        ),
    ]);
}

#[test]
fn the_service() {
    all(&[
        (
            "1.26 1.27 1.28",
            "old",
            &[
                ("row:lamp", "bar=Old data; tone=warn; row=lamp"),
                ("Tab", "bar=About auto"),
                ("F5", "bar=About auto; turns=true"),
            ],
        ),
        (
            "1.29 1.30",
            "old",
            &[
                ("F5 row:mist", "turns=true; service=true"),
                ("settle", "turns=false; service=false; row=mist"),
            ],
        ),
        (
            "2.5 2.6 2.7",
            "main",
            &[
                (
                    "edit:name text:Desk_f caret:2-4 F5",
                    "edit=true; text=Desk f; caret=2-4; turns=true; service=true",
                ),
                (
                    "settle wait:2700",
                    "edit=true; text=Desk f; caret=2-4; turns=false; service=false",
                ),
                ("Enter", "edit=false; name=Desk f"),
            ],
        ),
        (
            "2.8",
            "old",
            &[(
                "edit:name text:Desk_f caret:2-4 F5",
                "edit=true; text=Desk f; caret=2-4; turns=true",
            )],
        ),
        (
            "2.9",
            "main",
            &[(
                "F5 Up type:la caret:1-1 settle",
                "at=search; text=la; caret=1-1; turns=false",
            )],
        ),
        (
            "2.10 2.11",
            "main",
            &[(
                "F5 Alt+d settle Escape",
                "state=main; turns=false; service=false; rest=Fan rests",
            )],
        ),
        (
            "2.12 2.13 2.14",
            "main",
            &[
                ("F5", "bar=Looking around; tone=busy"),
                (
                    "row:lamp settle",
                    "rest=Lamp rests; look=awake; bar=Up to date",
                ),
                ("F5", "bar=Looking around"),
            ],
        ),
        (
            "3.4 3.5 3.6 3.7",
            "old",
            &[
                ("F5", "bar=Looking around; rest!=Old data"),
                ("settle", "bar=Up to date"),
                ("wait:2700", "bar=Fan rests; rest=Fan rests"),
                ("row:lamp row:fan", "bar=Fan rests"),
            ],
        ),
        (
            "3.8",
            "old",
            &[(
                "F5 row:lamp settle wait:2700",
                "bar=Lamp rests; rest=Lamp rests",
            )],
        ),
        (
            "3.9 3.10",
            "main",
            &[
                (
                    "F5 go:count settle",
                    "service=false; tone=warn; left=Some(4)",
                ),
                (
                    "Enter wait:20",
                    "state=main; service=false; rest=Fan rests; bar!=Looking around",
                ),
            ],
        ),
        (
            "4.30 4.31",
            "main",
            &[
                ("click:look", "bar=Looking around; look=asleep; turns=true"),
                ("settle", "look=awake; turns=false"),
            ],
        ),
        ("4.33", "prefs", &[("F5", "state=prefs; turns=true")]),
        (
            "4.34",
            "prefs",
            &[("edit:only Right F5", "edit=true; only=1")],
        ),
        (
            "5.21",
            "empty",
            &[("Alt+Enter F5", "state=prefs; turns=true; look=asleep")],
        ),
        (
            "5.24 5.25",
            "main",
            &[
                ("F5 Alt+w Alt+Enter", "look=asleep; turns=false"),
                ("Escape", "state=off; look=asleep; bar=All is off"),
            ],
        ),
        (
            "5.27 5.28",
            "main",
            &[
                ("F5 Alt+Enter", "turns=true; service=true"),
                ("settle", "look=awake; turns=false; state=prefs"),
            ],
        ),
    ]);
}

#[test]
fn settings_and_log() {
    all(&[
        (
            "4.1 4.2",
            "shut",
            &[
                ("Alt+Enter", "state=prefs; shut=false; at=only"),
                ("Alt+Enter", "state=main; shut=true; row=fan; at=list"),
            ],
        ),
        (
            "4.3",
            "main",
            &[("row:lamp Alt+Enter Escape", "state=main; row=lamp")],
        ),
        ("4.4", "main", &[("Alt+Enter Left", "state=main")]),
        (
            "4.5",
            "main",
            &[("edit:name Alt+Enter Alt+Enter", "at=name")],
        ),
        (
            "4.6 4.7",
            "main",
            &[
                ("Up type:l Alt+Enter", "state=prefs; rows=lamp,pump,soil"),
                ("Escape", "at=search; text=l"),
            ],
        ),
        ("4.9", "main", &[("Alt+Enter Down", "state=main; row=lamp")]),
        (
            "4.10",
            "prefs",
            &[("type:mi", "state=main; at=search; text=mi; rows=mist")],
        ),
        (
            "4.11 4.13 4.14",
            "main",
            &[
                ("Alt+Enter Enter Right Enter", "rows=fan,pump"),
                ("wait:500 Escape", "rows=fan,pump; state=main"),
                ("Alt+Enter", "only=1"),
            ],
        ),
        (
            "4.15 4.16",
            "main",
            &[(
                "Alt+Enter Tab Enter wait:500",
                "hide=on; rows=fan,lamp,pump,mist; heads=[Some(3), Some(1)]",
            )],
        ),
        (
            "4.17",
            "main",
            &[(
                "row:soil Alt+Enter Tab Enter wait:500 Escape wait:20",
                "state=main; row=fan; rows=fan,lamp,pump,mist",
            )],
        ),
        (
            "4.20 4.21",
            "off",
            &[("Alt+Enter", "state=prefs"), ("Escape", "state=off")],
        ),
        ("4.25", "down", &[("Alt+Enter", "state=prefs")]),
        (
            "4.26 4.27 4.28 4.29",
            "shut",
            &[
                ("F1", "state=prefs; tab=messages"),
                ("F1", "state=main; shut=true"),
                ("Alt+Enter", "tab=messages"),
                ("Ctrl+Tab", "tab=general"),
            ],
        ),
        (
            "4.35 4.36",
            "main",
            &[("click:gear", "state=prefs"), ("click:gear", "state=main")],
        ),
        ("3.43", "solo", &[("F1", "state=log")]),
        ("3.44", "main", &[("F1", "state=prefs; tab=messages")]),
        (
            "5.4 5.5 5.6",
            "main",
            &[
                ("edit:name text:Desk_f caret:2-4 Alt+Enter", "state=prefs"),
                ("Escape", "edit=true; at=name; text=Desk f; caret=2-4"),
                ("Escape", "name=Fan; edit=false"),
            ],
        ),
        (
            "5.7 5.8 5.9",
            "main",
            &[
                ("edit:name text:Desk_f caret:2-4 F1", "state=prefs"),
                ("Escape", "edit=true; at=name; text=Desk f; caret=2-4"),
                ("Escape", "name=Fan; edit=false"),
            ],
        ),
        (
            "5.10",
            "main",
            &[(
                "edit:name text:Desk_f Alt+Enter Down",
                "bar=Name unchanged; row=lamp",
            )],
        ),
        (
            "5.11",
            "main",
            &[(
                "Up type:lam caret:1-2 Alt+Enter Alt+Enter",
                "caret=1-2; at=search",
            )],
        ),
        ("5.20", "loading", &[("Alt+Enter Escape", "state=loading")]),
        (
            "5.23",
            "main",
            &[("Up type:zzz Alt+Enter Escape", "state=none")],
        ),
        (
            "5.33 5.34 5.35",
            "solo",
            &[
                ("F1", "state=log"),
                ("Escape", "state=solo"),
                ("F1 F1", "state=solo"),
            ],
        ),
        (
            "5.46 5.47",
            "main",
            &[
                ("F1", "state=prefs; at=nothing"),
                ("Down", "state=main; row=lamp"),
            ],
        ),
        (
            "5.56",
            "main",
            &[(
                "edit:level Right Right Alt+Enter Escape",
                "edit=true; level=50",
            )],
        ),
        (
            "5.67 5.68 5.69",
            "solo",
            &[
                ("edit:curve Up Left F1", "state=log"),
                ("Escape", "edit=true; at=curve; curve=6"),
                ("Escape", "curve=5; edit=false"),
            ],
        ),
        (
            "5.84",
            "many",
            &[("Alt+Enter Down", "state=many; row=lamp; picks=3")],
        ),
        (
            "5.86",
            "many",
            &[("Alt+Enter type:la", "state=many; rows=lamp; picks=3")],
        ),
    ]);
}

#[test]
fn the_search() {
    all(&[
        (
            "2.30",
            "main",
            &[("Up type:la Ctrl+Tab", "at=search; text=la; tab=two")],
        ),
        (
            "3.34",
            "main",
            &[
                ("point:idle/", "bar=About idle"),
                ("point:water", "bar=The water"),
            ],
        ),
        ("5.12", "main", &[("Up type:light", "rows=lamp")]),
        ("5.15", "main", &[("Up type:g_pu", "rows=pump")]),
        (
            "5.16 5.18",
            "main",
            &[
                (
                    "Alt+Enter Enter Right Enter wait:500 Escape F5 settle",
                    "rows=fan,pump",
                ),
                ("Up type:fa", "rows=fan"),
            ],
        ),
        (
            "5.63 5.64",
            "main",
            &[
                (
                    "Alt+Enter Enter Right Enter wait:500 Escape Up type:lamp",
                    "state=none",
                ),
                (
                    "Alt+Enter Enter Left Enter wait:500 Escape",
                    "state=main; rows=lamp; at=search",
                ),
            ],
        ),
        (
            "5.71",
            "empty",
            &[("Alt+Enter F5 type:b", "state=loading; at=search")],
        ),
        (
            "5.72",
            "main",
            &[
                (
                    "Alt+Enter Enter Right Right Enter wait:500 Escape",
                    "rows=lamp",
                ),
                ("Alt+d Enter", "state=none"),
            ],
        ),
        (
            "5.75 5.76",
            "main",
            &[
                (
                    "Alt+Enter Enter Right Enter wait:500 Escape Up type:lamp",
                    "state=none",
                ),
                ("Alt+Enter", "state=prefs"),
                ("Enter Left Enter wait:500 Escape", "state=main; rows=lamp"),
            ],
        ),
        (
            "5.81",
            "many",
            &[
                ("Up type:zzz", "state=none"),
                ("text:lamp", "state=many; rows=lamp; picks=3"),
            ],
        ),
        (
            "5.82",
            "many",
            &[(
                "Up type:zzz Escape",
                "state=many; picks=3; rows=fan,lamp,pump,mist,soil",
            )],
        ),
        (
            "5.92 5.93 5.94",
            "many",
            &[
                (
                    "Up type:lamp caret:2-4 Ctrl+a",
                    "at=search; caret=2-4; picks=5",
                ),
                ("Escape", "state=many; text=; picks=5"),
                ("Escape", "state=main"),
            ],
        ),
        (
            "5.95",
            "many",
            &[("Up type:lamp Alt+x", "at=search; caret=4-4; picks=2")],
        ),
        (
            "5.96",
            "main",
            &[("Up type:mi Alt+x", "state=many; at=search; caret=2-2")],
        ),
        (
            "5.99",
            "many",
            &[("Up type:lamp caret:1-4< Ctrl+a", "caret=1-4<")],
        ),
        (
            "5.100",
            "many",
            &[("Up type:lamp caret:1-4< Alt+Enter Escape", "caret=1-4<")],
        ),
        (
            "5.101",
            "many",
            &[("Up type:lamp caret:1-4< Alt+d Escape", "caret=1-4<")],
        ),
    ]);
}

/// 3.45: the words behind a sentence are looked up when it is shown.
#[test]
fn a_pointed_sentence_follows_its_words() {
    let mut desk = Desk::open("main");
    desk.run("point:water");
    assert_eq!(desk.bar(), "The water");
    let label = desk.garden.label("The water");
    desk.garden.reword(label, "Water it");
    assert_eq!(desk.bar(), "Water it");
}
