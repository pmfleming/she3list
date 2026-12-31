//! What the tables of the engine leave out: the mouse, and texts.

use crate::desk::Desk;

fn check(state: &str, steps: &[(&str, &str)]) {
    let mut desk = Desk::open(state);
    for (step, facts) in steps {
        desk.run(step);
        desk.check(facts);
    }
}

#[test]
fn a_slider_follows_the_hand_and_saves_once() {
    check(
        "main",
        &[
            ("drag:level/60", "level=30; at=level"),
            ("drag:level/150 drag:level/151", "level=75; edit=true"),
            ("drop", "level=75; edit=false"),
            ("wait:460", "bar=Level 75%"),
        ],
    );
}

#[test]
fn pulled_away_a_slider_goes_back() {
    check(
        "main",
        &[
            ("drag:level/150", "level=75"),
            ("drag:level/150/70", "level=40"),
            ("drop wait:1000", "level=40; edit=false"),
            ("drag:level/20 Escape drop", "level=40"),
        ],
    );
}

#[test]
fn a_pair_moves_the_nearer_mark() {
    check(
        "main",
        &[
            ("click:tab/two", "tab=two"),
            ("drag:span/40 drag:span/60 drop", "span=30-80"),
            ("drag:span/190 drop wait:500", "span=30-95"),
        ],
    );
}

#[test]
fn parts_of_a_field_are_pressed_by_themselves() {
    check(
        "main",
        &[
            ("click:idle/+ click:idle/+", "idle=17"),
            ("wait:500 click:idle/- wait:500", "idle=16; bar=Idle 16 min"),
            ("click:mode/4 wait:500", "mode=4"),
            ("click:idle/", "at=idle; edit=true"),
            ("type:20 Enter", "idle=20; edit=false"),
            ("click:tab/two click:addr/.3", "at=addr; edit=true"),
            ("type:9 Enter wait:500", "edit=false; bar=Addr 192.0.2.9/24"),
        ],
    );
}

#[test]
fn a_text_is_written_where_the_marker_is() {
    check(
        "main",
        &[
            // The first key opens the search and is its first letter.
            ("type:lam", "at=search; text=lam; rows=lamp; caret=3-3"),
            ("Shift+Left Shift+Left type:u", "text=lu; rows="),
            ("Backspace Backspace", "text="),
            ("click:name/", "at=name; edit=true; text=Lamp; caret=4-4"),
            (
                "Ctrl+a type:New_fan Left Backspace",
                "text=New fn; caret=5-5",
            ),
            ("Home Delete End type:!", "text=ew fn!"),
            ("Enter wait:500", "name=ew fn!; bar=Name ew fn!"),
            ("click:name/ type:x click:auto/", "edit=false; auto=off"),
        ],
    );
}

#[test]
fn a_secret_and_a_note_are_texts_too() {
    check(
        "main",
        &[
            ("click:tab/two click:pass/ type:fern Enter", "pass=mossfern"),
            (
                "click:note/ End Shift+Enter type:three",
                "text=one two\nthree",
            ),
            ("Enter", "note=one two\nthree"),
        ],
    );
}

#[test]
fn a_question_covers_the_panel() {
    check(
        "main",
        &[
            ("click:dig", "state=ask"),
            (
                "row:lamp click:auto/ click:water",
                "state=ask; row=fan; auto=on",
            ),
            ("click:no", "state=main"),
            ("click:dig click:yes", "state=main; row=lamp"),
        ],
    );
}

#[test]
fn the_pointer_says_what_a_thing_is() {
    check(
        "main",
        &[
            ("point:water", "bar=The water"),
            ("point:tab/two", "bar=Two"),
            ("point:level/", "bar=About level"),
            // What it was on is gone, and so are its words.
            ("point:water Up type:zzz", "state=none; bar=Nothing found"),
            ("away Escape", "bar=Fan rests"),
        ],
    );
}

#[test]
fn alt_lights_the_keys_after_a_while() {
    let mut desk = Desk::open("main");
    desk.run("alt:down wait:200");
    assert!(!desk.keys_are_lit());
    desk.run("wait:60");
    assert!(desk.keys_are_lit());
    desk.run("alt:up");
    assert!(!desk.keys_are_lit());
    // Alt and Tab leave the panel. Alt goes up where nobody here hears of it.
    desk.run("alt:down wait:300");
    desk.leave();
    assert!(!desk.keys_are_lit());
    desk.check("state=main");
}

#[test]
fn a_question_counts_down_by_itself() {
    check(
        "count",
        &[("wait:1100", "left=Some(3)"), ("wait:3000", "left=None")],
    );
}

/// 3.45: the words behind a sentence are looked up when it is shown.
#[test]
fn a_pointed_sentence_follows_its_words() {
    let mut desk = Desk::open("main");
    desk.run("point:water");
    desk.check("bar=The water");
    desk.reword("The water", "Water it");
    desk.check("bar=Water it");
}
