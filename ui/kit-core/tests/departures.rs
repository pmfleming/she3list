//! Where the engine departs from the original `kit.js` because the owner
//! decided so; `ENGINE.md` names the four places. Each test plays the shortest
//! case, on a panel made up for it.

use std::cell::Cell;

use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::{Control, Field, Value, Wording, Zone};
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, FieldId, Label, RowId, StateId, TabId};
use kit_core::core::input::{Act, Awaits, Effect, Handled, Input, Key, Press, Spot, Target};
use kit_core::core::say::{Say, Tone};
use kit_core::core::text::Selection;
use kit_core::core::view::{
    Bar, Chord, Command, Countdown, Goto, Homes, Look, Panel, Place, Question, Role, SearchBox,
    Shape, StateFacts, View,
};
use kit_core::desk::{Host, begin, repeated};

const NAME: Label = Label(0);
const FIELD: FieldId = FieldId(5);
const COMMAND: CommandId = CommandId(7);
const END: Selection = Selection {
    start: 1,
    end: 1,
    backward: false,
};

/// A drawing with nothing in it.
fn empty() -> View {
    View {
        shape: Shape::Alone,
        has_page: false,
        search: None,
        rows: vec![],
        selected: None,
        no_selection: true,
        fields: vec![],
        commands: vec![],
        tabs: vec![],
        open_tab: None,
        question: None,
        countdown: None,
        bar: Bar {
            says: NAME,
            at_rest: false,
            tone: Tone::Plain,
            holds: false,
            runs: false,
            told: false,
            look: Look {
                asleep: true,
                why: None,
                goto: None,
            },
            own_keys: false,
        },
        context: None,
        homes: Homes {
            after_settings: None,
            after_nothing: None,
        },
        start_on: None,
    }
}

/// A command that leads to a state.
fn leads_to(state: u32) -> Command {
    Command {
        id: COMMAND,
        key: Chord::None,
        name: NAME,
        place: Place::Top,
        role: Role::Plain,
        asleep: false,
        why: None,
        done: None,
        done_off: None,
        goto: Some(Goto::State(StateId(state))),
        holding: None,
        primary: false,
        direct: false,
        on_esc: false,
        on_space: false,
    }
}

/// A field with the text "A".
fn words() -> Field {
    Field {
        id: FIELD,
        name: NAME,
        zone: Zone::Page,
        control: Control::Words {
            text: vec![65],
            chosen: END,
            note: false,
        },
        wording: Wording {
            unit: NAME,
            zero: None,
            format: 0,
        },
        help: None,
        rule: None,
        off: false,
        why: None,
        wait: None,
        acts: false,
        view_only: false,
        secret: false,
        first: false,
        tells: false,
        looks: false,
        marked_wrong: false,
        mixed: false,
        saving: false,
        waits: false,
        failed: None,
        good: None,
        fresh: false,
        leads_to: None,
        does: None,
    }
}

/// The number of that field instead, between 0 and `max`.
fn slider(value: i64, max: i64) -> Field {
    Field {
        control: Control::Slider {
            value,
            min: 0,
            max,
            step: 1,
            big: 0,
            stops: vec![],
        },
        ..words()
    }
}

/// A row that leads nowhere.
fn row(id: u32) -> Row {
    Row {
        id: RowId(id),
        name: vec![65],
        text: vec![65],
        words: vec![],
        kinds: vec![],
        quiet: false,
        helper: false,
        allowed: true,
        leads_to: None,
        enter: None,
        heading: 0,
        place: 0,
        hidden: false,
    }
}

/// A list of one row with an open page beside it.
fn list_and_page() -> View {
    let mut view = empty();
    view.shape = Shape::Open;
    view.has_page = true;
    view.rows = vec![row(1)];
    view
}

/// The states 1 to 3, of which 2 may be the log, and 1 may start in the search.
fn panel(log: bool, in_search: bool) -> Panel {
    let state = |id| StateFacts {
        id: StateId(id),
        settings: false,
        service: false,
        laid_over: None,
        alone: false,
        stay: false,
        any: false,
        in_search: in_search && id == 1,
    };
    Panel {
        states: vec![state(1), state(2), state(3)],
        nothing: None,
        refresh: None,
        log: log.then_some(StateId(2)),
        log_tab: None,
        only: None,
        ranked: false,
        single: false,
        stays: false,
        hides: false,
        retry: u32::from('r'),
    }
}

/// One input and everything that follows from it. `draw` draws the states.
fn turn(e: &mut Engine, now: u64, input: Input, draw: &dyn Fn(StateId) -> View) -> Vec<Effect> {
    let mut told = vec![];
    let mut out = e.handle(now, input);
    loop {
        told.append(&mut out.effects);
        let next = match out.awaits {
            Awaits::Nothing => return told,
            Awaits::Drawing(state) => Input::Drawn(Box::new(draw(state))),
            Awaits::Answer => Input::Answered,
        };
        out = e.handle(now, next);
    }
}

fn start(panel: Panel, draw: &dyn Fn(StateId) -> View) -> Engine {
    let mut e = Engine::new(panel);
    turn(&mut e, 0, Input::Drawn(Box::new(draw(StateId(1)))), draw);
    e
}

fn key(key: Key) -> Input {
    Input::Key(Press {
        key,
        alt: false,
        ctrl: false,
        shift: false,
        meta: false,
    })
}

fn command() -> Input {
    Input::Press(Target::Command(COMMAND))
}

/// Opens the field and types over it.
fn type_b(e: &mut Engine, now: u64, draw: &dyn Fn(StateId) -> View) {
    turn(
        e,
        now,
        Input::Press(Target::Field(FIELD, Spot::Whole)),
        draw,
    );
    let (text, chosen) = (vec![66], END);
    turn(e, now, Input::Typed { text, chosen }, draw);
}

/// The draft that waits behind something.
fn waiting(e: &Engine) -> Option<(FieldId, Value)> {
    e.carried().map(|c| (c.field, c.draft.clone()))
}

/// The value of the only field.
fn shown(e: &Engine) -> Option<Value> {
    e.value_at(0)
}

// ---- a waiting draft is kept ----

/// State 1 has the field, 2 is the log and leads to 3, and 3 leads to 1.
fn log_and_beyond(state: StateId) -> View {
    let mut view = empty();
    match state.0 {
        1 => view.fields = vec![words()],
        2 => view.commands = vec![leads_to(3)],
        _ => view.commands = vec![leads_to(1)],
    }
    view
}

/// A draft waits behind the log. A command leads out of the log to a third
/// state, and F1 there opens the log once more. The original overwrites the
/// draft; here it goes on waiting, and comes back where its field is.
#[test]
fn a_draft_behind_the_log_outlives_a_second_log() {
    let draw = &log_and_beyond;
    let mut e = start(panel(true, false), draw);
    type_b(&mut e, 1, draw);
    let kept = Some((FIELD, Value::Words(vec![66])));
    let mut told = vec![];
    for (input, state) in [
        (key(Key::F(1)), 2),
        (command(), 3),
        (key(Key::F(1)), 2),
        (key(Key::Escape), 3),
        (command(), 1),
        (key(Key::F(1)), 2),
    ] {
        told.append(&mut turn(&mut e, 2, input, draw));
        assert_eq!((e.state(), waiting(&e)), (StateId(state), kept.clone()));
    }
    told.append(&mut turn(&mut e, 3, key(Key::Escape), draw));
    assert!(!told.contains(&Effect::DraftLost(FIELD)));
    assert_eq!((e.state(), waiting(&e)), (StateId(1), None));
    assert!(e.edit().is_some() && e.is_changed());
    assert_eq!(shown(&e), Some(Value::Words(vec![66])));
}

/// The first draft stays. What is open when the log opens again is left, and
/// the bar says so.
#[test]
fn an_edit_gives_way_to_the_draft_that_waits() {
    const OTHER: Label = Label(9);
    let draw = |state: StateId| {
        let mut view = log_and_beyond(state);
        if state.0 == 3 {
            view.fields = vec![Field {
                id: FieldId(6),
                name: OTHER,
                ..words()
            }];
        }
        view
    };
    let mut e = start(panel(true, false), &draw);
    type_b(&mut e, 1, &draw);
    turn(&mut e, 2, key(Key::F(1)), &draw);
    turn(&mut e, 3, command(), &draw);
    turn(
        &mut e,
        4,
        Input::Press(Target::Field(FieldId(6), Spot::Whole)),
        &draw,
    );
    let (text, chosen) = (vec![67], END);
    turn(&mut e, 5, Input::Typed { text, chosen }, &draw);
    turn(&mut e, 6, key(Key::F(1)), &draw);
    assert_eq!(waiting(&e), Some((FIELD, Value::Words(vec![66]))));
    assert!(e.message().is_some_and(|w| w.say == Say::Unchanged(OTHER)));
}

/// The field is drawn again with a lower limit while it is edited. The value
/// it had before does not fit any more, so leaving it cannot bring that back,
/// and the panel hears that what was typed is not saved.
#[test]
fn a_draft_in_place_of_a_value_that_no_longer_fits_is_told() {
    let draw = |max: i64| {
        move |_| {
            let mut view = empty();
            view.fields = vec![slider(max.min(9), max)];
            view.search = Some(SearchBox {
                asleep: false,
                text: vec![],
            });
            view
        }
    };
    let mut e = start(panel(false, false), &draw(9));
    let field = Input::Press(Target::Field(FIELD, Spot::Whole));
    turn(&mut e, 1, field, &draw(9));
    for _ in 0..4 {
        turn(&mut e, 1, key(Key::Left), &draw(9));
    }
    turn(&mut e, 2, Input::Act(Act::Show(StateId(1))), &draw(5));
    assert!(e.is_changed() && shown(&e) == Some(Value::Amount(5)));
    let told = turn(&mut e, 3, Input::IntoSearch, &draw(5));
    assert!(told.contains(&Effect::DraftLost(FIELD)));
}

/// A value that was refused is still shown. The panel hears when what it draws
/// anew takes its place.
#[test]
fn a_refused_value_that_is_replaced_is_told() {
    let number = |value| {
        let mut view = empty();
        view.fields = vec![
            Field {
                control: Control::Number {
                    value: Some(value),
                    min: 0,
                    max: 6,
                    step: 1,
                },
                ..words()
            },
            Field {
                id: FieldId(6),
                ..words()
            },
        ];
        view
    };
    let draw = |_| number(3);
    let mut e = start(panel(false, false), &draw);
    turn(
        &mut e,
        1,
        Input::Press(Target::Field(FIELD, Spot::Whole)),
        &draw,
    );
    turn(&mut e, 1, key(Key::Char(u32::from('9'))), &draw);
    let other = Input::Press(Target::Field(FieldId(6), Spot::Whole));
    turn(&mut e, 1, key(Key::Enter), &draw);
    turn(&mut e, 2, other, &draw);
    assert_eq!(shown(&e), Some(Value::Number(Some(9))));
    let follow = |value| Input::Act(Act::Follow(Box::new(number(value)), false));
    let told = turn(&mut e, 3, follow(9), &draw);
    assert!(!told.contains(&Effect::DraftLost(FIELD)));
    let told = turn(&mut e, 3, follow(4), &draw);
    assert!(told.contains(&Effect::DraftLost(FIELD)));
}

/// The log leads back to a state that now asks something. The draft is not
/// opened beneath the question, where nobody could see it; it goes on waiting.
#[test]
fn a_draft_does_not_come_back_beneath_a_question() {
    let asks = Cell::new(false);
    let draw = |state: StateId| {
        let mut view = log_and_beyond(state);
        if state.0 == 1 && asks.get() {
            view.question = Some(Question {
                says: NAME,
                esc: Goto::State(StateId(1)),
                firm: None,
            });
        }
        view
    };
    let mut e = start(panel(true, false), &draw);
    type_b(&mut e, 1, &draw);
    turn(&mut e, 2, key(Key::F(1)), &draw);
    asks.set(true);
    let told = turn(&mut e, 3, key(Key::Escape), &draw);
    assert_eq!((e.state(), e.edit().is_some()), (StateId(1), false));
    assert_eq!(waiting(&e), Some((FIELD, Value::Words(vec![66]))));
    assert!(!told.contains(&Effect::DraftLost(FIELD)));
}

/// The drawing beneath a question changes meanwhile: the field now holds many
/// values, the first of them the one that was typed. The draft that comes back
/// is still what the user typed, so Enter saves it.
#[test]
fn a_draft_that_comes_back_into_a_mixed_field_can_be_saved() {
    let mixed = Cell::new(false);
    let draw = |state: StateId| {
        let mut view = log_and_beyond(state);
        if state.0 == 1 && mixed.get() {
            view.fields = vec![Field {
                mixed: true,
                control: Control::Words {
                    text: vec![66],
                    chosen: END,
                    note: false,
                },
                ..words()
            }];
        }
        view
    };
    let mut e = start(panel(true, false), &draw);
    type_b(&mut e, 1, &draw);
    turn(&mut e, 2, key(Key::F(1)), &draw);
    mixed.set(true);
    turn(&mut e, 3, key(Key::Escape), &draw);
    assert!(e.edit().is_some() && e.is_changed());
    let told = turn(&mut e, 4, key(Key::Enter), &draw);
    assert!(told.contains(&Effect::Save(FIELD, Value::Words(vec![66]))));
}

/// The panel opens a field that is open already. The original takes the draft
/// for the old value; the panel hears that it did.
#[test]
fn a_field_the_panel_opens_again_is_told() {
    let draw = &log_and_beyond;
    let mut e = start(panel(false, false), draw);
    type_b(&mut e, 1, draw);
    let told = turn(&mut e, 2, Input::Act(Act::Edit(FIELD, true)), draw);
    assert!(told.contains(&Effect::DraftLost(FIELD)));
    assert!(e.edit().is_some() && !e.is_changed());
}

// ---- the marker goes on when the search falls asleep ----

/// A command leads to the same state, and there the search box now sleeps. The
/// original leaves the marker in it. Here it goes to the first thing that can
/// be used: the list if it has rows, or else the first field.
#[test]
fn the_marker_leaves_a_search_that_fell_asleep() {
    let draw = |asleep, rows, fields| {
        move |_| {
            let mut view = empty();
            view.search = Some(SearchBox {
                asleep,
                text: vec![],
            });
            view.commands = vec![leads_to(1)];
            view.rows = if rows { vec![row(1)] } else { vec![] };
            view.fields = if fields { vec![words()] } else { vec![] };
            view
        }
    };
    for (rows, fields, to) in [
        (true, true, Focus::List),
        (false, true, Focus::Field),
        (false, false, Focus::Field),
    ] {
        let mut e = start(panel(false, true), &draw(false, rows, fields));
        assert!(e.focus() == Focus::Search && e.search_open());
        turn(&mut e, 1, command(), &draw(true, rows, fields));
        assert_eq!((e.state(), e.search_open()), (StateId(1), false));
        assert_eq!(e.focus(), to);
        assert_eq!(e.field_place(), (!rows && fields).then_some(0));
    }
}

/// The log gives the marker back to its field only if the field can be seen.
#[test]
fn the_log_gives_no_marker_to_a_field_on_a_closed_tab() {
    let draw = |zone| {
        move |state: StateId| {
            let mut view = list_and_page();
            if state.0 == 1 {
                view.fields = vec![Field { zone, ..words() }];
            }
            view
        }
    };
    let mut e = start(panel(true, false), &draw(Zone::Page));
    turn(&mut e, 1, key(Key::Tab), &draw(Zone::Page));
    assert_eq!((e.focus(), e.field_id()), (Focus::Field, Some(FIELD)));
    turn(&mut e, 2, key(Key::F(1)), &draw(Zone::Page));
    turn(&mut e, 3, key(Key::Escape), &draw(Zone::Tab(TabId(1))));
    assert_eq!((e.state(), e.focus()), (StateId(1), Focus::List));
}

// ---- a countdown starts when the one before it ran out ----

/// A question with a countdown, which then leads to `next`.
fn counts(seconds: u32, next: u32) -> View {
    let mut view = empty();
    view.question = Some(Question {
        says: NAME,
        esc: Goto::State(StateId(next)),
        firm: None,
    });
    view.countdown = Some(Countdown {
        seconds,
        in_bar: false,
    });
    view
}

/// A question counts one second and then leads to one that counts a hundred.
/// In the original the second count starts when the clock is next heard, here
/// at the moment the first ran out. So it is all the same in how many pieces
/// the time arrives.
#[test]
fn a_countdown_starts_when_the_one_before_it_ran_out() {
    let draw = |state: StateId| {
        if state.0 == 1 {
            counts(1, 2)
        } else {
            counts(100, 1)
        }
    };
    let mut all = vec![];
    for pieces in [
        &[3000][..],
        &[1500, 3000],
        &[1000, 3000],
        &[999, 1001, 3000],
    ] {
        let mut e = start(panel(false, false), &draw);
        for now in pieces {
            turn(&mut e, *now, Input::Tick, &draw);
        }
        assert_eq!((e.state(), e.seconds_left()), (StateId(2), Some(98)));
        all.push(e);
    }
    assert!(all.iter().all(|e| Some(e) == all.first()));
}

/// While the engine waits for a drawing its clock stands still. The next input
/// brings it up to date.
#[test]
fn the_clock_stands_still_while_the_engine_waits() {
    let draw = |state: StateId| {
        let mut view = empty();
        if state.0 == 1 {
            view.commands = vec![leads_to(2)];
        }
        view
    };
    let mut e = start(panel(false, false), &draw);
    e.handle(1, command());
    let out = e.handle(1, Input::Answered);
    assert_eq!(out.awaits, Awaits::Drawing(StateId(2)));
    e.handle(700, Input::Drawn(Box::new(counts(2, 2))));
    turn(&mut e, 1001, Input::Tick, &draw);
    assert_eq!(e.seconds_left(), Some(1));
}

// ---- Escape leads out of the panel ----

fn escape(e: &mut Engine) -> Handled {
    let out = e.handle(1, key(Key::Escape));
    assert_eq!((out.effects.len(), out.awaits), (0, Awaits::Nothing));
    out.handled
}

/// Escape in the list folds the page away, and is then handed to the shell,
/// which closes the panel. The original keeps it and does nothing.
#[test]
fn escape_in_the_list_leads_out_of_the_panel() {
    let mut e = start(panel(false, false), &|_| list_and_page());
    assert!(e.focus() == Focus::List && !e.is_shut());
    assert_eq!(escape(&mut e), Handled::Used);
    assert!(e.is_shut());
    assert_eq!(escape(&mut e), Handled::ToShell);
    assert!(e.is_shut() && e.focus() == Focus::List);

    // Without a page to fold it goes at once.
    let alone = |_| View {
        rows: vec![row(1)],
        ..empty()
    };
    let mut e = start(panel(false, false), &alone);
    assert_eq!(escape(&mut e), Handled::ToShell);

    // ← only folds; it never leaves the panel.
    let mut e = start(panel(false, false), &|_| list_and_page());
    for _ in 0..2 {
        assert_eq!(e.handle(1, key(Key::Left)).handled, Handled::Used);
        assert!(e.is_shut());
    }
}

/// Escape on a field that only rests goes back to the list first.
#[test]
fn escape_on_a_field_goes_to_the_list_first() {
    let draw = |_| View {
        fields: vec![words()],
        ..list_and_page()
    };
    let mut e = start(panel(false, false), &draw);
    turn(&mut e, 1, key(Key::Tab), &draw);
    assert_eq!(e.focus(), Focus::Field);
    assert_eq!(escape(&mut e), Handled::Used);
    assert_eq!((e.focus(), e.is_shut()), (Focus::List, false));
    assert_eq!(escape(&mut e), Handled::Used);
    assert_eq!(escape(&mut e), Handled::ToShell);
}

/// A command marked for Escape still has it.
#[test]
fn a_command_marked_for_escape_has_it() {
    let draw = |_| View {
        commands: vec![Command {
            on_esc: true,
            goto: None,
            ..leads_to(1)
        }],
        ..list_and_page()
    };
    let mut e = start(panel(false, false), &draw);
    for _ in 0..2 {
        let out = e.handle(1, key(Key::Escape));
        assert_eq!(out.handled, Handled::Used);
        assert_eq!(
            out.effects,
            [Effect::Command {
                id: COMMAND,
                on: None
            }]
        );
        e.handle(1, Input::Answered);
        assert!(!e.is_shut());
    }
}

// ---- names in a drawing ----

/// Two fields, or two commands, with one name are found, and a build for tests
/// stops at the drawing.
#[test]
fn a_name_stands_once_in_a_drawing() {
    let other = |id| Field {
        id: FieldId(id),
        ..words()
    };
    let mut view = empty();
    view.fields = vec![other(1), other(2), other(3)];
    view.commands = vec![leads_to(1)];
    assert_eq!(repeated(&view), (vec![], vec![]));
    view.fields = vec![other(1), other(2), other(1), other(1)];
    view.commands = vec![leads_to(1), leads_to(2)];
    assert_eq!(repeated(&view), (vec![FieldId(1)], vec![COMMAND]));

    struct Draws(View);
    impl Host for Draws {
        fn draw(&mut self, _: StateId) -> View {
            self.0.clone()
        }
        fn hear(&mut self, _: &Engine, _: &Effect) -> Vec<Act> {
            vec![]
        }
    }
    let mut e = Engine::new(panel(false, false));
    let begun = std::panic::AssertUnwindSafe(|| begin(&mut e, &mut Draws(view), 0));
    assert_eq!(
        std::panic::catch_unwind(begun).is_err(),
        cfg!(debug_assertions)
    );
}
