//! Where the engine departs from the original `kit.js` because the owner
//! decided so; `ENGINE.md` names the places. Each test plays the shortest
//! case, on a panel made up for it.

use std::cell::{Cell, RefCell};

use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::{Choice, Control, Field, Layout, Value, Wording, Zone};
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, FieldId, Label, OptionId, RowId, StateId, TabId};
use kit_core::core::input::{Act, Awaits, Effect, Grip, Handled, Input, Key, Press, Spot, Target};
use kit_core::core::ruler::Point;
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
        tab_keeps: false,
        view_only: false,
        secret: false,
        first: false,
        tells: false,
        looks: false,
        invalid: false,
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
        away: false,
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

/// The same, and the first time the panel is waited for, it does `acts` before it
/// answers.
fn turn_doing(
    e: &mut Engine,
    now: u64,
    input: Input,
    acts: Vec<Act>,
    draw: &dyn Fn(StateId) -> View,
) -> Vec<Effect> {
    let out = e.handle(now, input);
    assert_eq!(out.awaits, Awaits::Answer);
    let mut told = out.effects;
    for act in acts {
        told.append(&mut e.handle(now, Input::Act(act)).effects);
        while let Awaits::Drawing(state) = e.awaits() {
            told.append(&mut e.handle(now, Input::Drawn(Box::new(draw(state)))).effects);
        }
    }
    told.append(&mut turn(e, now, Input::Answered, draw));
    told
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
                why: None,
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

// ---- a waiting draft learns what its field holds now ----

/// That field with another text.
fn holding(letter: u32) -> Field {
    Field {
        control: Control::Words {
            text: vec![letter],
            chosen: END,
            note: false,
        },
        ..words()
    }
}

/// The text of the only field, and the value that Escape would bring back.
fn shown_and_before(e: &Engine) -> (Option<Value>, Option<Value>) {
    (shown(e), e.edit().map(|d| d.before.clone()))
}

fn text(letter: u32) -> Value {
    Value::Words(vec![letter])
}

/// This letter takes the place of the text.
fn typing(letter: u32) -> Input {
    Input::Typed {
        text: vec![letter],
        chosen: END,
    }
}

/// The only field is pressed.
fn press() -> Input {
    Input::Press(Target::Field(FIELD, Spot::Whole))
}

/// B waits behind the log. Another way leads to its field, where C is saved.
/// When the log is left, B is back, and Escape gives C. The original gives A,
/// which the field no longer holds.
#[test]
fn a_draft_behind_the_log_comes_back_over_what_was_saved() {
    let draw = &log_and_beyond;
    let mut e = start(panel(true, false), draw);
    type_b(&mut e, 1, draw);
    for input in [key(Key::F(1)), command(), command()] {
        turn(&mut e, 2, input, draw);
    }
    assert_eq!((e.state(), shown(&e)), (StateId(1), Some(text(65))));
    turn(
        &mut e,
        3,
        Input::Press(Target::Field(FIELD, Spot::Whole)),
        draw,
    );
    let (letter, chosen) = (vec![67], END);
    let typed = Input::Typed {
        text: letter,
        chosen,
    };
    turn(&mut e, 3, typed, draw);
    let told = turn(&mut e, 3, key(Key::Enter), draw);
    assert!(told.contains(&Effect::Save(FIELD, text(67))));
    turn(&mut e, 5000, Input::Tick, draw);
    turn(&mut e, 5000, key(Key::F(1)), draw);
    turn(&mut e, 5000, key(Key::Escape), draw);
    assert_eq!(shown_and_before(&e), (Some(text(66)), Some(text(67))));
    let told = turn(&mut e, 5001, key(Key::Escape), draw);
    assert_eq!((shown(&e), e.edit()), (Some(text(67)), None));
    assert!(told.contains(&Effect::Discarded(FIELD)));
}

/// What lies over state 1, and how one gets there and back.
fn covers() -> [(Panel, Input, Input); 3] {
    let mut with = panel(false, false);
    if let Some(state) = with.states.get_mut(1) {
        state.settings = true;
    }
    let settings = || Input::Act(Act::Settings(None));
    [
        (panel(true, false), key(Key::F(1)), key(Key::Escape)),
        (with, settings(), settings()),
        (panel(false, false), command(), key(Key::Escape)),
    ]
}

/// State 1 with this field, under a log, settings or a question in state 2.
fn covered_by(state: StateId, field: Field) -> View {
    let mut view = with_settings(state);
    view.fields = vec![];
    if state.0 == 1 {
        view.commands.push(Command {
            goto: Some(Goto::State(StateId(2))),
            ..leads_to(2)
        });
        view.commands.remove(1);
        view.fields = vec![field];
    }
    view
}

/// Begins an edit, covers it, lets the field come to hold `news`, and uncovers
/// it. `typed`: B was typed before.
fn news_behind(typed: bool, news: u32, seen: impl Fn(&mut Engine, &dyn Fn(StateId) -> View)) {
    for (at, (panel, there, back)) in covers().into_iter().enumerate() {
        let now = Cell::new(65);
        let draw = |state: StateId| {
            let mut view = covered_by(state, holding(now.get()));
            if at == 2 && state.0 == 2 {
                view.question = asks(1);
            }
            view
        };
        let mut e = start(panel, &draw);
        if typed {
            type_b(&mut e, 1, &draw);
        } else {
            turn(&mut e, 1, press(), &draw);
        }
        turn(&mut e, 2, there, &draw);
        assert_eq!(e.state(), StateId(2), "cover {at}");
        now.set(news);
        turn(&mut e, 3, back, &draw);
        assert_eq!(e.state(), StateId(1), "cover {at}");
        seen(&mut e, &draw);
    }
}

/// The same with news from the service, behind the log, the settings and a
/// question: the draft is back, and Escape gives what the field holds now.
#[test]
fn a_waiting_draft_comes_back_over_news() {
    news_behind(true, 67, |e, draw| {
        assert_eq!(shown_and_before(e), (Some(text(66)), Some(text(67))));
        assert!(e.is_changed());
        turn(e, 4, key(Key::Escape), draw);
        assert_eq!((shown(e), e.edit()), (Some(text(67)), None));
    });
}

/// Enter saves the draft over the newer value.
#[test]
fn a_draft_that_waited_can_be_saved_over_news() {
    news_behind(true, 67, |e, draw| {
        let told = turn(e, 4, key(Key::Enter), draw);
        assert!(told.contains(&Effect::Save(FIELD, text(66))));
    });
}

/// If nothing was typed, the news show, chosen as a whole like a text that was just
/// opened. So Enter cannot save an old value that nobody typed.
#[test]
fn an_edit_in_which_nothing_was_typed_comes_back_with_the_news() {
    news_behind(false, 67, |e, draw| {
        assert_eq!(shown_and_before(e), (Some(text(67)), Some(text(67))));
        let field = e.view().fields.first();
        let chosen = field.and_then(|f| f.control.selection());
        assert_eq!(chosen, Some(Selection::all(1)));
        let told = turn(e, 4, key(Key::Enter), draw);
        assert!(told.contains(&Effect::Save(FIELD, text(67))));
        assert!(!told.contains(&Effect::Save(FIELD, text(65))));
    });
}

/// Nothing was typed, and news came while the old A stayed in sight. Then the field
/// holds A again. What the panel heard of A is over, and it is told so before it hears
/// that the edit is open. The same if A goes, because the edit had been covered.
#[test]
fn an_old_text_that_nobody_typed_does_not_go_in_silence() {
    for covered in [true, false] {
        for last in [65, 68] {
            let now = Cell::new(65);
            let draw = |state| covered_by(state, holding(now.get()));
            let mut e = start(panel(true, false), &draw);
            turn(&mut e, 1, press(), &draw);
            now.set(67);
            let told = turn(&mut e, 2, Input::Act(Act::Show(StateId(1))), &draw);
            assert!(!told.contains(&Effect::DraftLost(FIELD)));
            assert_eq!(shown_and_before(&e), (Some(text(65)), Some(text(67))));
            now.set(last);
            let told = if covered {
                turn(&mut e, 3, key(Key::F(1)), &draw);
                turn(&mut e, 4, key(Key::Escape), &draw)
            } else {
                turn(&mut e, 3, Input::Act(Act::Show(StateId(1))), &draw)
            };
            let lost = told.iter().position(|x| *x == Effect::DraftLost(FIELD));
            let open = told.iter().position(|x| *x == Effect::Editing(FIELD));
            assert_eq!(lost.is_some(), covered || last == 65);
            assert!(lost.is_none() || lost < open);
            assert_eq!(e.is_changed(), !covered && last == 68);
        }
    }
}

/// B was typed and then the old A again. That counts as typed: the text stays, and
/// Escape gives the news.
#[test]
fn what_was_typed_and_taken_back_counts_as_typed() {
    let now = Cell::new(65);
    let draw = |state| covered_by(state, holding(now.get()));
    let mut e = start(panel(true, false), &draw);
    type_b(&mut e, 1, &draw);
    turn(&mut e, 1, typing(65), &draw);
    assert!(!e.is_changed());
    turn(&mut e, 2, key(Key::F(1)), &draw);
    now.set(67);
    turn(&mut e, 3, key(Key::Escape), &draw);
    assert_eq!(shown_and_before(&e), (Some(text(65)), Some(text(67))));
}

/// B was refused, and its field is opened again. Nothing was typed since, but B was
/// typed before that, so it is not thrown away.
#[test]
fn a_refused_text_that_was_opened_again_counts_as_typed() {
    let now = Cell::new(65);
    let draw = |state: StateId| {
        let mut field = holding(now.get());
        field.invalid = now.get() == 65;
        covered_by(state, field)
    };
    let mut e = start(panel(true, false), &draw);
    type_b(&mut e, 1, &draw);
    turn(&mut e, 2, key(Key::Enter), &draw);
    turn(&mut e, 3, press(), &draw);
    turn(&mut e, 4, key(Key::F(1)), &draw);
    now.set(67);
    turn(&mut e, 5, key(Key::Escape), &draw);
    assert_eq!(shown_and_before(&e), (Some(text(66)), Some(text(67))));
}

/// A refused text that waited is still refused, and Escape gives the news.
#[test]
fn a_refused_draft_comes_back_over_news() {
    let now = Cell::new(65);
    let draw = |state: StateId| {
        let mut field = holding(now.get());
        field.invalid = now.get() == 65;
        covered_by(state, field)
    };
    let mut e = start(panel(true, false), &draw);
    type_b(&mut e, 1, &draw);
    let told = turn(&mut e, 2, key(Key::Enter), &draw);
    assert!(told.contains(&Effect::Invalid(FIELD)));
    type_b(&mut e, 3, &draw);
    turn(&mut e, 4, key(Key::F(1)), &draw);
    now.set(67);
    turn(&mut e, 5, key(Key::Escape), &draw);
    assert_eq!(shown_and_before(&e), (Some(text(66)), Some(text(67))));
    let good = e.view().fields.first().and_then(|f| f.good.clone());
    assert_eq!(good, Some(text(67)));
    turn(&mut e, 6, key(Key::Escape), &draw);
    assert_eq!((shown(&e), e.edit()), (Some(text(67)), None));
}

/// A known limit. The field is drawn with the very text that waits. That may be news,
/// or a panel that draws what is being typed; the engine cannot tell. Escape gives the
/// older value, until the next news.
#[test]
fn a_draft_that_its_field_holds_already_keeps_the_older_value() {
    news_behind(true, 66, |e, draw| {
        assert_eq!(shown_and_before(e), (Some(text(66)), Some(text(65))));
        turn(e, 4, follow(holding(67)), draw);
        assert_eq!(shown_and_before(e), (Some(text(66)), Some(text(67))));
    });
}

// ---- news under an open edit that nothing covers ----

/// The panel lays a new drawing of its only field over what is open.
fn follow(field: Field) -> Input {
    let view = covered_by(StateId(1), field);
    Input::Act(Act::Follow(Box::new(view), false))
}

/// The two ways in which news reach an open edit that nothing covers: a whole new
/// drawing, and one that is laid over what is open. B was typed if `typed`; then the
/// field comes to hold what `news` says.
fn news_under(typed: bool, news: Field, seen: impl Fn(&mut Engine, &dyn Fn(StateId) -> View)) {
    for whole in [true, false] {
        let now = RefCell::new(holding(65));
        let draw = |state| covered_by(state, now.borrow().clone());
        let mut e = start(panel(true, false), &draw);
        if typed {
            type_b(&mut e, 1, &draw);
        } else {
            turn(&mut e, 1, press(), &draw);
        }
        now.replace(news.clone());
        let input = if whole {
            Input::Act(Act::Show(StateId(1)))
        } else {
            follow(news.clone())
        };
        turn(&mut e, 2, input, &draw);
        seen(&mut e, &draw);
    }
}

/// The draft stays, and Escape gives what the field holds now. The original gives the
/// value from when the edit began, over the newer one.
#[test]
fn escape_gives_the_news_that_came_under_an_open_edit() {
    news_under(true, holding(67), |e, draw| {
        assert_eq!(shown_and_before(e), (Some(text(66)), Some(text(67))));
        let told = turn(e, 3, key(Key::Escape), draw);
        assert_eq!((shown(e), e.edit()), (Some(text(67)), None));
        assert!(told.contains(&Effect::Changed(FIELD, text(67))));
    });
}

/// What was saved goes before what is drawn, here as in every field.
#[test]
fn escape_gives_what_was_saved_and_not_what_is_drawn() {
    let draw = |state| covered_by(state, holding(65));
    let mut e = start(panel(true, false), &draw);
    type_b(&mut e, 1, &draw);
    turn(&mut e, 2, key(Key::Enter), &draw);
    turn(&mut e, 5000, press(), &draw);
    turn(&mut e, 5000, typing(68), &draw);
    turn(&mut e, 5001, follow(holding(67)), &draw);
    assert_eq!(shown_and_before(&e), (Some(text(68)), Some(text(66))));
}

/// The text never changes beneath the caret, also if nothing was typed. Only Escape
/// gives the news. Whoever leaves the field is not told that it was left unchanged:
/// there was nothing of his in it.
#[test]
fn a_text_that_is_looked_at_stays_when_news_come() {
    news_under(false, holding(67), |e, draw| {
        assert_eq!(shown_and_before(e), (Some(text(65)), Some(text(67))));
        let mut left = e.clone();
        turn(&mut left, 3, key(Key::Escape), draw);
        assert_eq!((shown(&left), left.edit()), (Some(text(67)), None));
        let way = Input::Press(Target::Elsewhere);
        turn(&mut left, 3, press(), draw);
        turn(&mut left, 3, way, draw);
        assert!(left.message().is_none());
    });
}

/// The keys that save what is open, and the panel that asks for it.
fn saving() -> [Input; 4] {
    let shift_tab = Input::Key(Press {
        key: Key::Tab,
        alt: false,
        ctrl: false,
        shift: true,
        meta: false,
    });
    [
        key(Key::Enter),
        key(Key::Tab),
        shift_tab,
        Input::Act(Act::Save),
    ]
}

/// Was nothing saved, and was the panel told that the edit is over?
fn is_dropped(told: &[Effect]) -> bool {
    told.contains(&Effect::Discarded(FIELD)) && !told.iter().any(|x| matches!(x, Effect::Save(..)))
}

/// Nothing was typed, and the field has come to hold another value than the one in
/// sight. Enter closes the edit and the news show. The old text is saved by nobody.
#[test]
fn enter_never_saves_an_old_text_that_nobody_typed() {
    news_under(false, holding(67), |e, draw| {
        for input in saving() {
            let mut e = e.clone();
            let told = turn(&mut e, 3, input, draw);
            assert!(is_dropped(&told), "{told:?}");
            assert!(told.contains(&Effect::Changed(FIELD, text(67))));
            assert_eq!((shown(&e), e.edit()), (Some(text(67)), None));
            assert!(e.message().is_none());
        }
    });
}

/// The same in a field that leads to another state: nothing is saved, so it does not
/// lead there. A value that is saved does.
#[test]
fn an_old_text_that_nobody_typed_leads_nowhere() {
    let leads = |letter| Field {
        leads_to: Some(StateId(3)),
        ..holding(letter)
    };
    for (typed, whole) in [(false, true), (false, false), (true, true), (true, false)] {
        let now = RefCell::new(leads(65));
        let draw = |state| covered_by(state, now.borrow().clone());
        let mut open = start(panel(true, false), &draw);
        if typed {
            type_b(&mut open, 1, &draw);
        } else {
            turn(&mut open, 1, press(), &draw);
        }
        now.replace(leads(67));
        let news = match whole {
            true => Input::Act(Act::Show(StateId(1))),
            false => follow(leads(67)),
        };
        turn(&mut open, 2, news, &draw);
        for input in saving() {
            let mut e = open.clone();
            let told = turn(&mut e, 3, input, &draw);
            if typed {
                assert!(told.contains(&Effect::Save(FIELD, text(66))), "{told:?}");
                assert_eq!(e.state(), StateId(3));
            } else {
                assert!(is_dropped(&told), "{told:?}");
                assert_eq!((e.state(), shown(&e)), (StateId(1), Some(text(67))));
            }
        }
    }
}

/// Only a field that does something can be refused. The value of any other is kept before
/// the panel hears of it, so to open the field again does not hold the engine back.
#[test]
fn a_field_that_does_nothing_leads_on_though_it_is_opened_again() {
    for (acts, state) in [(false, StateId(3)), (true, StateId(1))] {
        let draw = |at| {
            let field = Field {
                leads_to: Some(StateId(3)),
                acts,
                tab_keeps: true,
                ..holding(65)
            };
            covered_by(at, field)
        };
        let mut open = start(panel(true, false), &draw);
        type_b(&mut open, 1, &draw);
        for input in saving() {
            let mut e = open.clone();
            let again = vec![Act::Edit(FIELD, true)];
            let told = turn_doing(&mut e, 2, input, again, &draw);
            assert!(told.contains(&Effect::Save(FIELD, text(66))), "{told:?}");
            assert_eq!(e.state(), state, "acts: {acts}");
        }
    }
}

/// It closes too if the service is busy or the old text is wrong by now: there is
/// nothing to save, and so nothing to wait for or to refuse.
#[test]
fn an_old_text_that_nobody_typed_waits_for_nothing() {
    let busy = Field {
        wait: Some(NAME),
        ..holding(65)
    };
    let draw = |state| covered_by(state, busy.clone());
    let mut e = start(panel(true, false), &draw);
    turn(&mut e, 1, press(), &draw);
    turn(&mut e, 2, follow(holding(67)), &draw);
    for act in [Act::Invalid(FIELD, false), Act::Invalid(FIELD, true)] {
        let mut e = e.clone();
        turn(&mut e, 3, Input::Act(act), &draw);
        let told = turn(&mut e, 4, key(Key::Enter), &draw);
        assert!(is_dropped(&told), "{told:?}");
        assert_eq!((shown(&e), e.edit()), (Some(text(67)), None));
    }
}

/// The news are that the field stands for several values, one of which is in sight.
/// Nobody has asked for it to be given to all of them.
#[test]
fn enter_saves_nothing_if_the_field_has_come_to_stand_for_several_values() {
    let several = |letter| Field {
        mixed: true,
        ..holding(letter)
    };
    news_under(false, several(65), |e, draw| {
        let told = turn(e, 3, key(Key::Enter), draw);
        assert!(is_dropped(&told), "{told:?}");
        let mixed = e.view().fields.first().map(|f| f.mixed);
        assert_eq!((shown(e), mixed), (Some(text(65)), Some(true)));
    });
}

/// What was typed is saved, over the news too.
#[test]
fn enter_saves_what_was_typed_over_news() {
    news_under(true, holding(67), |e, draw| {
        for input in saving() {
            let told = turn(&mut e.clone(), 3, input, draw);
            assert!(told.contains(&Effect::Save(FIELD, text(66))));
        }
    });
}

/// But once it has been out of sight it shows the news, as nothing was typed.
#[test]
fn what_nobody_typed_is_not_kept_for_having_seen_news() {
    news_under(false, holding(67), |e, draw| {
        turn(e, 3, key(Key::F(1)), draw);
        let told = turn(e, 4, key(Key::Escape), draw);
        assert_eq!(shown_and_before(e), (Some(text(67)), Some(text(67))));
        // The panel has heard last that the field shows A.
        assert!(told.contains(&Effect::DraftLost(FIELD)));
    });
}

/// The news are that the field stands for several values, and then for one again.
#[test]
fn escape_gives_several_values_if_the_field_has_come_to_stand_for_them() {
    let several = Field {
        mixed: true,
        ..holding(67)
    };
    news_under(true, several, |e, draw| {
        let mut one = e.clone();
        turn(e, 3, key(Key::Escape), draw);
        let mixed = |e: &Engine| e.view().fields.first().map(|f| f.mixed);
        assert_eq!((shown(e), mixed(e)), (Some(text(67)), Some(true)));
        turn(&mut one, 3, follow(holding(68)), draw);
        turn(&mut one, 4, key(Key::Escape), draw);
        assert_eq!((shown(&one), mixed(&one)), (Some(text(68)), Some(false)));
    });
}

// ---- a field that is open already is opened again ----

/// The only field as a number, a choice or a text, with one value and another one.
fn kinds() -> [(Field, Value, Value); 3] {
    let option = |id| Choice {
        id: OptionId(id),
        name: NAME,
        asleep: false,
        why: None,
    };
    let number = Control::Number {
        value: Some(5),
        min: 0,
        max: 9,
        step: 1,
    };
    let pick = Control::Pick {
        options: vec![option(1), option(2), option(3)],
        chosen: Some(OptionId(1)),
        layout: Layout::Line,
    };
    let of = |control| Field { control, ..words() };
    let picked = |id| Value::Pick(Some(OptionId(id)));
    [
        (of(number), Value::Number(Some(5)), Value::Number(Some(7))),
        (of(pick), picked(1), picked(2)),
        (words(), text(65), text(66)),
    ]
}

/// The user presses a field that is open, or the panel opens it again. What was typed
/// stays, and Escape gives what the field holds. The original takes the draft for the
/// old value, and Escape gives that.
#[test]
fn a_field_that_is_opened_again_keeps_its_edit() {
    for (field, old, new) in kinds() {
        let draw = |state| covered_by(state, field.clone());
        let again = [press(), Input::Act(Act::Edit(FIELD, true))];
        for input in again {
            let mut e = start(panel(true, false), &draw);
            turn(&mut e, 1, press(), &draw);
            turn(&mut e, 2, Input::Act(Act::Put(FIELD, new.clone())), &draw);
            let edit = e.edit().cloned();
            let told = turn(&mut e, 3, input, &draw);
            assert!(!told.contains(&Effect::DraftLost(FIELD)));
            assert_eq!((e.edit(), shown(&e)), (edit.as_ref(), Some(new.clone())));
            assert!(e.is_changed() && edit.is_some_and(|it| it.typed));
            let told = turn(&mut e, 4, key(Key::Escape), &draw);
            assert_eq!((shown(&e), e.edit()), (Some(old.clone()), None));
            assert!(told.contains(&Effect::Changed(FIELD, old.clone())));
        }
    }
}

/// The same after news: Escape gives the new value.
#[test]
fn a_field_that_is_opened_again_has_heard_the_news() {
    news_under(true, holding(67), |e, draw| {
        turn(e, 3, Input::Act(Act::Edit(FIELD, true)), draw);
        assert_eq!(shown_and_before(e), (Some(text(66)), Some(text(67))));
    });
}

/// Nothing was typed, and the field is opened again. That types nothing either.
#[test]
fn to_open_a_field_again_is_not_typing() {
    news_under(false, holding(67), |e, draw| {
        turn(e, 3, Input::Act(Act::Edit(FIELD, true)), draw);
        assert_eq!(shown_and_before(e), (Some(text(65)), Some(text(67))));
        let told = turn(e, 4, key(Key::Enter), draw);
        assert!(is_dropped(&told), "{told:?}");
    });
}

/// A number was typed, and the service is busy. A press on plus is refused, but it
/// leaves the edit open, and Escape gives the old value, not the one that was typed.
#[test]
fn a_press_that_cannot_be_saved_leaves_the_old_value_to_escape() {
    let [(number, old, new), ..] = kinds();
    let busy = Field {
        wait: Some(NAME),
        ..number
    };
    let draw = |state| covered_by(state, busy.clone());
    let mut e = start(panel(true, false), &draw);
    turn(&mut e, 1, press(), &draw);
    turn(&mut e, 2, Input::Act(Act::Put(FIELD, new)), &draw);
    let plus = Input::Press(Target::Field(FIELD, Spot::More));
    let told = turn(&mut e, 3, plus, &draw);
    assert!(!told.iter().any(|x| matches!(x, Effect::Save(..))));
    assert_eq!(shown(&e), Some(Value::Number(Some(8))));
    turn(&mut e, 4, key(Key::Escape), &draw);
    assert_eq!(shown(&e), Some(old));
}

/// The field stood for several values when it was opened. Opened again after typing,
/// Escape still gives the several values.
#[test]
fn a_mixed_field_that_is_opened_again_is_still_mixed_for_escape() {
    let several = Field {
        mixed: true,
        ..words()
    };
    let draw = |state| covered_by(state, several.clone());
    let mut e = start(panel(true, false), &draw);
    type_b(&mut e, 1, &draw);
    turn(&mut e, 2, Input::Act(Act::Edit(FIELD, true)), &draw);
    turn(&mut e, 3, key(Key::Escape), &draw);
    let mixed = e.view().fields.first().map(|f| f.mixed);
    assert_eq!((shown(&e), mixed), (Some(text(65)), Some(true)));
}

/// A value that the panel sets and remembers as saved is what the field holds.
#[test]
fn escape_gives_what_the_panel_has_set() {
    let draw = |state| covered_by(state, holding(65));
    let mut e = start(panel(true, false), &draw);
    type_b(&mut e, 1, &draw);
    turn(&mut e, 2, Input::Act(Act::Set(FIELD, text(67))), &draw);
    turn(&mut e, 3, typing(68), &draw);
    assert_eq!(shown_and_before(&e), (Some(text(68)), Some(text(67))));
}

/// The hand rests on a panel's own picture, news come, and it lets go. Nothing was
/// changed, so nothing is saved, and the picture shows the news.
#[test]
fn a_touch_without_a_change_saves_nothing_over_news() {
    let own = |letter| Field {
        control: Control::Own {
            value: vec![letter],
            editing: 0,
            up_down: false,
            left_right: false,
            said: None,
        },
        ..words()
    };
    let draw = |state| covered_by(state, own(65));
    let mut e = start(panel(true, false), &draw);
    let grip = Grip {
        point: Point { x: 1, width: 100 },
        y: 0,
        beyond: 0,
        picture: true,
    };
    turn(&mut e, 1, Input::DragStart(FIELD, grip), &draw);
    turn(&mut e, 2, follow(own(67)), &draw);
    let told = turn(&mut e, 3, Input::DragEnd, &draw);
    assert!(!told.iter().any(|t| matches!(t, Effect::Save(..))));
    assert_eq!((shown(&e), e.edit()), (Some(Value::Own(vec![67])), None));
}

// ---- Tab keeps what is in the hand ----

const NEXT: FieldId = FieldId(6);
const LAST: FieldId = FieldId(4);

/// Shift and Tab.
fn back() -> Input {
    Input::Key(Press {
        key: Key::Tab,
        alt: false,
        ctrl: false,
        shift: true,
        meta: false,
    })
}

/// Three fields; the one in the middle does something when it is saved, and the
/// panel keeps its value by itself.
fn three(tab_keeps: bool) -> View {
    let of = |id| Field { id, ..words() };
    let middle = Field {
        acts: true,
        tab_keeps,
        ..of(FIELD)
    };
    View {
        fields: vec![of(LAST), middle, of(NEXT)],
        ..empty()
    }
}

/// Where the marker is, and whether that field is open.
fn marked(e: &Engine) -> (Option<FieldId>, bool) {
    let field = e.field_place().and_then(|i| e.view().fields.get(i));
    (field.map(|f| f.id), e.edit().is_some())
}

/// The field does something, and says that Tab keeps what is in the hand. Tab and
/// Shift Tab then tell the panel what Enter tells it, and go on. Only Escape gives the
/// old value back, so the panel can tell the keys apart.
#[test]
fn tab_keeps_what_is_in_the_hand() {
    let draw = |_| three(true);
    let mut open = start(panel(false, false), &draw);
    type_b(&mut open, 1, &draw);
    let save = Effect::Save(FIELD, text(66));
    let given_up = Effect::Discarded(FIELD);
    for (input, to) in [
        (key(Key::Enter), (Some(FIELD), false)),
        (key(Key::Tab), (Some(NEXT), true)),
        (back(), (Some(LAST), true)),
    ] {
        let mut e = open.clone();
        let told = turn(&mut e, 2, input, &draw);
        assert!(
            told.contains(&save) && !told.contains(&given_up),
            "{told:?}"
        );
        assert_eq!(marked(&e), to);
    }
    let told = turn(&mut open, 2, key(Key::Escape), &draw);
    assert!(told.contains(&given_up) && !told.contains(&save));
    assert_eq!(
        (
            marked(&open),
            told.contains(&Effect::Changed(FIELD, text(65)))
        ),
        ((Some(FIELD), false), true)
    );
}

/// A field that does something and does not ask for it is left by Tab as before: to go
/// past it never does what it does.
#[test]
fn tab_past_a_field_that_does_something_does_nothing() {
    let draw = |_| three(false);
    let mut open = start(panel(false, false), &draw);
    type_b(&mut open, 1, &draw);
    for input in [key(Key::Tab), back()] {
        let told = turn(&mut open.clone(), 2, input, &draw);
        assert!(is_dropped(&told), "{told:?}");
    }
}

/// What may not be saved is not saved by Tab either, and Tab stops there as Enter does. A
/// wrong value stays in sight as refused, and its field keeps the marker; the next Tab goes
/// on. While the service is busy the edit stays open, as with any field.
#[test]
fn tab_saves_nothing_that_enter_would_not() {
    let with = |change: fn(&mut Field)| {
        move |_| {
            let mut view = three(true);
            view.fields.iter_mut().skip(1).take(1).for_each(change);
            view
        }
    };
    let saves = |told: &[Effect]| told.iter().any(|x| matches!(x, Effect::Save(..)));
    let middle = |e: &Engine| e.view().fields.get(1).map(|f| f.control.value());

    let draw = with(|f| f.invalid = true);
    let mut open = start(panel(false, false), &draw);
    type_b(&mut open, 1, &draw);
    for input in [key(Key::Enter), key(Key::Tab), back()] {
        let mut e = open.clone();
        let told = turn(&mut e, 2, input, &draw);
        assert!(told.contains(&Effect::Invalid(FIELD)) && !saves(&told));
        assert!(!told.contains(&Effect::Editing(NEXT)), "{told:?}");
        assert_eq!(marked(&e), (Some(FIELD), false));
        assert_eq!(middle(&e), Some(text(66)));
        turn(&mut e, 3, key(Key::Tab), &draw);
        assert_eq!(marked(&e).0, Some(NEXT));
        assert_eq!(middle(&e), Some(text(66)));
    }

    let draw = with(|f| f.wait = Some(NAME));
    let mut e = start(panel(false, false), &draw);
    type_b(&mut e, 1, &draw);
    let told = turn(&mut e, 2, key(Key::Tab), &draw);
    assert!(!saves(&told));
    assert_eq!(marked(&e), (Some(FIELD), true));
}

/// The panel opens the field again before it answers the save, because the value cannot
/// be taken now. Then neither Enter nor Tab goes on, the value stays in the hand, and
/// Escape gives what the field held before all that. Nobody has to tell the engine so.
#[test]
fn a_save_that_the_panel_refuses_leaves_the_edit_as_it_was() {
    let draw = |_| three(true);
    let held = |e: &Engine| {
        let value = e.view().fields.get(1).map(|f| f.control.value());
        (value, e.edit().map(|it| (it.before.clone(), it.typed)))
    };
    let put = Act::Put(FIELD, text(66));
    for input in [key(Key::Enter), key(Key::Tab), back()] {
        for more in [vec![], vec![put.clone()]] {
            let mut e = start(panel(false, false), &draw);
            type_b(&mut e, 1, &draw);
            // Refused twice: the second time is as the first.
            for now in [2, 3] {
                let mut acts = vec![Act::Edit(FIELD, true)];
                acts.extend(more.clone());
                let told = turn_doing(&mut e, now, input.clone(), acts, &draw);
                assert!(told.contains(&Effect::Save(FIELD, text(66))));
                assert_eq!(marked(&e), (Some(FIELD), true));
                assert_eq!(held(&e), (Some(text(66)), Some((text(65), true))));
                assert!(e.is_changed());
            }
            turn(&mut e, 4, key(Key::Escape), &draw);
            assert_eq!(held(&e), (Some(text(65)), None));
        }
    }
}

/// What is in the field, and what its edit knows: what Escape gives, and if it was typed.
fn in_the_hand(e: &Engine) -> (Option<Value>, Option<(Value, bool)>) {
    let value = e.view().fields.get(1).map(|f| f.control.value());
    (value, e.edit().map(|it| (it.before.clone(), it.typed)))
}

/// The panel draws all fields with this letter over what is open.
fn drawn_over(letter: u32) -> Act {
    let mut view = three(true);
    let all = view.fields.iter_mut();
    all.for_each(|f| f.control = holding(letter).control);
    Act::Follow(Box::new(view), false)
}

/// News of the field before the panel refuses are what Escape gives then, and what was
/// typed stays in the hand. What the panel sets, and a new drawing, end the edit.
#[test]
fn a_refused_save_hears_news() {
    let draw = |_| three(true);
    let set = Act::Set(FIELD, text(67));
    for (act, now) in [
        (drawn_over(67), (66, 67, true)),
        // The panel draws what was typed: that is no news.
        (drawn_over(66), (66, 65, true)),
        (set, (67, 67, false)),
        (Act::Show(StateId(1)), (65, 65, false)),
    ] {
        let mut e = start(panel(false, false), &draw);
        type_b(&mut e, 1, &draw);
        let acts = vec![act, Act::Edit(FIELD, true)];
        turn_doing(&mut e, 2, key(Key::Enter), acts, &draw);
        let (shows, before, typed) = now;
        assert_eq!(
            in_the_hand(&e),
            (Some(text(shows)), Some((text(before), typed)))
        );
    }
}

/// Once the panel has answered, the new value is what the field holds. A new drawing and
/// a reset end the remembered edit as well: it does not come back into the field that
/// stands at its place then.
#[test]
fn an_edit_that_was_saved_does_not_come_back() {
    let draw = |state: StateId| {
        let mut view = three(true);
        if let (2, Some(field)) = (state.0, view.fields.get_mut(1)) {
            *field = Field {
                id: FieldId(9),
                ..holding(70)
            };
        }
        view
    };
    let edit = Act::Edit(FIELD, true);
    let saves = || {
        let mut e = start(panel(false, false), &draw);
        type_b(&mut e, 1, &draw);
        e
    };
    let mut e = saves();
    turn(&mut e, 2, key(Key::Enter), &draw);
    turn(&mut e, 3, Input::Act(edit.clone()), &draw);
    assert_eq!(in_the_hand(&e), (Some(text(66)), Some((text(66), false))));

    let mut e = saves();
    let acts = vec![Act::Show(StateId(2)), Act::Edit(FieldId(9), true)];
    turn_doing(&mut e, 2, key(Key::Enter), acts, &draw);
    assert_eq!(e.state(), StateId(2));
    assert_eq!(in_the_hand(&e), (Some(text(70)), Some((text(70), false))));
    turn(&mut e, 3, key(Key::Escape), &draw);
    assert_eq!(in_the_hand(&e), (Some(text(70)), None));

    let mut e = saves();
    turn_doing(&mut e, 2, key(Key::Enter), vec![Act::Reset, edit], &draw);
    assert_eq!(in_the_hand(&e), (Some(text(66)), Some((text(66), false))));
}

/// Before it answers, the panel puts the marker on another field, draws this one with
/// another value, and opens it again. What was typed is gone from it, so nothing of its
/// edit comes back. If it is drawn with what was typed, the edit goes on as it was.
#[test]
fn an_edit_does_not_come_back_over_a_value_that_was_replaced() {
    let draw = |_| three(true);
    for opens in [true, false] {
        for (letter, now) in [(67, (67, 67, false)), (66, (66, 65, true))] {
            let mut e = start(panel(false, false), &draw);
            type_b(&mut e, 1, &draw);
            let acts = vec![
                Act::Edit(NEXT, opens),
                drawn_over(letter),
                Act::Edit(FIELD, true),
            ];
            turn_doing(&mut e, 2, key(Key::Enter), acts, &draw);
            let (shows, before, typed) = now;
            assert_eq!(
                in_the_hand(&e),
                (Some(text(shows)), Some((text(before), typed)))
            );
            turn(&mut e, 3, key(Key::Escape), &draw);
            assert_eq!(in_the_hand(&e), (Some(text(before)), None));
        }
    }
}

/// A field that leads to another state goes there once its value is saved. If the panel
/// refuses it, or the value is wrong, or nothing was to be saved, the engine stays: the
/// field, the marker and the value are where they were.
#[test]
fn a_field_that_leads_on_stays_until_its_value_is_saved() {
    let with = |change: fn(&mut Field)| {
        move |_: StateId| {
            let mut view = three(true);
            if let Some(field) = view.fields.get_mut(1) {
                field.leads_to = Some(StateId(2));
                change(field);
            }
            view
        }
    };
    let gone = |told: &[Effect]| {
        told.iter()
            .any(|x| matches!(x, Effect::Show(_) | Effect::DraftLost(_)))
    };
    let saves = |told: &[Effect]| told.iter().any(|x| matches!(x, Effect::Save(..)));
    let plain = with(|_| {});
    for input in [key(Key::Enter), key(Key::Tab), back()] {
        let mut e = start(panel(false, false), &plain);
        type_b(&mut e, 1, &plain);
        let told = turn(&mut e, 2, input.clone(), &plain);
        assert!(told.contains(&Effect::Save(FIELD, text(66))));
        assert_eq!(e.state(), StateId(2));

        // Refused, and then taken.
        let mut e = start(panel(false, false), &plain);
        type_b(&mut e, 1, &plain);
        let acts = vec![Act::Edit(FIELD, true)];
        let told = turn_doing(&mut e, 2, input.clone(), acts, &plain);
        assert!(told.contains(&Effect::Save(FIELD, text(66))));
        assert!(!gone(&told), "{told:?}");
        assert_eq!((e.state(), marked(&e)), (StateId(1), (Some(FIELD), true)));
        assert_eq!(in_the_hand(&e), (Some(text(66)), Some((text(65), true))));
        turn(&mut e, 3, input.clone(), &plain);
        assert_eq!(e.state(), StateId(2));

        // Wrong.
        let wrong = with(|f| f.invalid = true);
        let mut e = start(panel(false, false), &wrong);
        type_b(&mut e, 1, &wrong);
        let told = turn(&mut e, 2, input.clone(), &wrong);
        assert!(told.contains(&Effect::Invalid(FIELD)), "{told:?}");
        assert!(!gone(&told) && !saves(&told), "{told:?}");
        assert_eq!((e.state(), marked(&e)), (StateId(1), (Some(FIELD), false)));
        assert_eq!(in_the_hand(&e), (Some(text(66)), None));
    }
    // Several values, and nobody has chosen one.
    let mixed = with(|f| f.mixed = true);
    let mut e = start(panel(false, false), &mixed);
    turn(&mut e, 1, Input::Act(Act::Edit(FIELD, true)), &mixed);
    let told = turn(&mut e, 2, key(Key::Enter), &mixed);
    assert!(!gone(&told) && !saves(&told), "{told:?}");
    assert_eq!(e.state(), StateId(1));
}

/// The hand still holds a panel's own picture when Enter saves it, or Tab goes on to the
/// next field. Then it holds nothing any more: what it does is not for the saved field.
#[test]
fn a_hand_that_goes_on_after_its_edit_was_saved_is_not_told() {
    let draw = |_| {
        let mut view = three(true);
        for f in &mut view.fields {
            f.control = Control::Own {
                value: vec![65],
                editing: 0,
                up_down: false,
                left_right: false,
                said: None,
            };
        }
        view
    };
    let grip = Grip {
        point: Point { x: 1, width: 100 },
        y: 0,
        beyond: 0,
        picture: true,
    };
    let dragged = |told: &[Effect]| told.iter().any(|x| matches!(x, Effect::Dragged { .. }));
    for input in [key(Key::Enter), key(Key::Tab), key(Key::Escape)] {
        let mut e = start(panel(false, false), &draw);
        turn(&mut e, 1, Input::DragStart(FIELD, grip), &draw);
        let moved = Act::Put(FIELD, Value::Own(vec![66]));
        turn(&mut e, 2, Input::Act(moved), &draw);
        assert!(dragged(&turn(&mut e, 3, Input::DragMove(grip), &draw)));
        turn(&mut e, 4, input, &draw);
        let told = turn(&mut e, 5, Input::DragMove(grip), &draw);
        assert!(!dragged(&told), "{told:?}");
    }
}

/// A field that is pulled: one that the panel reads by itself, and a slider. Both do something.
fn pulled() -> [Field; 2] {
    let own = Control::Own {
        value: vec![65],
        editing: 0,
        up_down: true,
        left_right: true,
        said: None,
    };
    let own = Field {
        control: own,
        ..words()
    };
    [own, slider(20, 100)].map(|field| Field {
        acts: true,
        tab_keeps: true,
        ..field
    })
}

/// The hand, so far along the line.
fn grips(x: i32) -> Grip {
    Grip {
        point: Point { x, width: 100 },
        y: 0,
        beyond: 0,
        picture: false,
    }
}

/// The value that a key or the hand gives such a field.
fn moved(field: &Field) -> Input {
    let to = match &field.control {
        Control::Own { .. } => Value::Own(vec![66]),
        _ => Value::Number(Some(90)),
    };
    Input::Act(Act::Put(FIELD, to))
}

/// Does something come of it: a value that is saved, changed or read by the panel?
fn is_done(told: &[Effect]) -> bool {
    told.iter().any(|it| {
        matches!(
            it,
            Effect::Save(..) | Effect::Changed(..) | Effect::Dragged { .. }
        )
    })
}

/// The settings, the log or a question covers a field while the hand has it. The hold is over,
/// also if the page comes back before the hand lets go. What was in the field is still open and
/// waits for a key.
#[test]
fn a_hold_ends_with_its_page() {
    for field in pulled() {
        for (at, (panel, there, back)) in covers().into_iter().enumerate() {
            let draw = |state: StateId| {
                let mut view = covered_by(state, field.clone());
                if at == 2 && state.0 == 2 {
                    view.question = asks(1);
                }
                view
            };
            let mut e = start(panel, &draw);
            turn(&mut e, 1, Input::DragStart(FIELD, grips(20)), &draw);
            turn(&mut e, 2, moved(&field), &draw);
            let draft = shown(&e);
            turn(&mut e, 3, there, &draw);
            assert!(e.gesture().is_none_or(|it| it.dead));
            turn(&mut e, 4, back, &draw);
            assert_eq!((e.state(), shown(&e)), (StateId(1), draft.clone()));
            for input in [Input::DragMove(grips(70)), Input::DragEnd] {
                let told = turn(&mut e, 5, input, &draw);
                assert!(!is_done(&told), "{told:?}");
                assert!(e.edit().is_some() && shown(&e) == draft);
            }
            let told = turn(&mut e, 6, key(Key::Enter), &draw);
            assert!(told.iter().any(|it| matches!(it, Effect::Save(..))));
        }
    }
}

/// A key has ended the edit that the hand was in, and the field is opened again while the button
/// is still down. That edit is not the hand's: it moves nothing there, and letting go saves
/// nothing.
#[test]
fn a_hold_ends_with_its_edit() {
    for field in pulled() {
        for over in [key(Key::Enter), key(Key::Tab), back(), key(Key::Escape)] {
            let draw = |state| covered_by(state, field.clone());
            let mut e = start(panel(false, false), &draw);
            turn(&mut e, 1, Input::DragStart(FIELD, grips(20)), &draw);
            turn(&mut e, 2, over, &draw);
            assert_eq!(e.edit(), None);
            turn(&mut e, 3, Input::Act(Act::Edit(FIELD, true)), &draw);
            turn(&mut e, 3, moved(&field), &draw);
            let draft = shown(&e);
            for input in [Input::DragMove(grips(70)), Input::DragEnd] {
                let told = turn(&mut e, 4, input, &draw);
                assert!(!is_done(&told), "{told:?}");
                assert!(e.edit().is_some() && shown(&e) == draft);
            }
        }
    }
}

/// The page is drawn anew while the hand is in a field. The hand goes on, and letting go saves.
#[test]
fn a_hold_goes_on_when_its_page_is_drawn_anew() {
    for field in pulled() {
        let draw = |state| covered_by(state, field.clone());
        let mut e = start(panel(false, false), &draw);
        turn(&mut e, 1, Input::DragStart(FIELD, grips(20)), &draw);
        for show in [Act::Show(StateId(1)), Act::Go(Goto::State(StateId(1)))] {
            turn(&mut e, 2, Input::Act(show), &draw);
            let told = turn(&mut e, 3, Input::DragMove(grips(70)), &draw);
            assert!(is_done(&told), "{told:?}");
        }
        let told = turn(&mut e, 4, Input::DragEnd, &draw);
        assert!(told.iter().any(|it| matches!(it, Effect::Save(..))));
    }
}

/// Two states have a field of the same name. A draft waits behind the log, and there
/// the same field is open with another draft when the first comes back. The second
/// gives way: the panel hears that it is lost, and Escape gives what the field holds.
#[test]
fn a_draft_that_gives_way_to_one_that_waited_is_told() {
    let draw = |state: StateId| {
        let mut view = empty();
        if state.0 < 3 {
            view.fields = vec![holding(64 + state.0)];
        }
        view
    };
    let mut e = start(panel(true, false), &draw);
    type_b(&mut e, 1, &draw);
    turn(&mut e, 2, key(Key::F(1)), &draw);
    assert_eq!(e.state(), StateId(2));
    turn(&mut e, 3, press(), &draw);
    turn(&mut e, 3, typing(67), &draw);
    let told = turn(&mut e, 4, key(Key::F(1)), &draw);
    assert_eq!(e.state(), StateId(1));
    assert!(told.contains(&Effect::DraftLost(FIELD)), "{told:?}");
    assert_eq!(shown_and_before(&e), (Some(text(66)), Some(text(65))));
    turn(&mut e, 5, key(Key::Escape), &draw);
    assert_eq!((shown(&e), e.edit()), (Some(text(65)), None));
}

// ---- where nobody else keeps a draft, the panel hears of it ----

/// A question that Escape leads out of, to a state.
fn asks(esc: u32) -> Option<Question> {
    Some(Question {
        says: NAME,
        esc: Goto::State(StateId(esc)),
        firm: None,
    })
}

/// A command takes a draft along to a question. Before it answers, the panel
/// opens another field and changes that. Only one of the two can wait behind the
/// question: the first does, and the panel hears of the other.
#[test]
fn a_draft_opened_on_the_way_to_a_question_is_told() {
    const OTHER: FieldId = FieldId(6);
    let draw = |state: StateId| {
        let mut view = empty();
        if state.0 == 1 {
            let other = Field {
                id: OTHER,
                ..words()
            };
            view.fields = vec![words(), other];
            view.commands = vec![leads_to(2)];
        } else {
            view.question = asks(1);
        }
        view
    };
    let mut e = start(panel(false, false), &draw);
    type_b(&mut e, 1, &draw);
    let acts = vec![
        Act::Edit(OTHER, true),
        Act::Put(OTHER, Value::Words(vec![67])),
    ];
    let told = turn_doing(&mut e, 2, command(), acts, &draw);
    assert_eq!(e.state(), StateId(2));
    assert_eq!(waiting(&e), Some((FIELD, Value::Words(vec![66]))));
    assert!(told.contains(&Effect::DraftLost(OTHER)));
    assert!(!told.contains(&Effect::DraftLost(FIELD)));
}

/// The panel looks again while a field of "nothing found" is edited. The list is
/// drawn first, now with a question over it, and as nothing is found there
/// either, "nothing found" comes back. The marker was in the search by then, so
/// it goes back there, and the draft has no place left.
#[test]
fn a_draft_that_a_question_gives_back_to_the_search_is_told() {
    let asked = Cell::new(false);
    let draw = |state: StateId| {
        let mut view = empty();
        view.search = Some(SearchBox {
            asleep: false,
            why: None,
            text: vec![],
        });
        if state.0 == 2 {
            view.fields = vec![words()];
        } else {
            view.rows = vec![row(1)];
            view.question = if asked.get() { asks(2) } else { None };
        }
        view
    };
    let mut finds_nothing = panel(false, false);
    finds_nothing.nothing = Some(StateId(2));
    let mut e = start(finds_nothing, &draw);
    let looked_for = Input::Search {
        text: vec![90],
        folded: vec![90],
        chosen: END,
    };
    turn(&mut e, 1, looked_for, &draw);
    assert_eq!(e.state(), StateId(2));
    type_b(&mut e, 2, &draw);
    asked.set(true);
    let told = turn(&mut e, 3, Input::Act(Act::Again), &draw);
    assert_eq!((e.state(), e.asks()), (StateId(2), false));
    assert_eq!((e.focus(), e.edit().is_some()), (Focus::Search, false));
    assert_eq!(waiting(&e), None);
    assert!(told.contains(&Effect::DraftLost(FIELD)));
}

/// State 1 has the field, 2 is the settings. Both have the button for them and a
/// command that does its work where it stands.
fn with_settings(state: StateId) -> View {
    let mut view = empty();
    let button = Command {
        id: CommandId(8),
        role: Role::Settings,
        goto: None,
        ..leads_to(1)
    };
    let works = Command {
        goto: None,
        ..leads_to(1)
    };
    view.commands = vec![button, works];
    if state.0 == 1 {
        view.fields = vec![words()];
    }
    view
}

/// A draft of state 1 waits behind the settings.
fn behind_the_settings(draw: &dyn Fn(StateId) -> View) -> Engine {
    let mut panel = panel(false, false);
    if let Some(state) = panel.states.get_mut(1) {
        state.settings = true;
    }
    let mut e = start(panel, draw);
    type_b(&mut e, 1, draw);
    turn(&mut e, 1, Input::Act(Act::Settings(None)), draw);
    assert_eq!(e.state(), StateId(2));
    assert_eq!(waiting(&e), Some((FIELD, Value::Words(vec![66]))));
    e
}

/// The settings are closed over a drawing that now asks something and has a
/// field of its own open. There is no bar to say it in, so the panel hears.
#[test]
fn a_draft_behind_the_settings_that_finds_a_question_is_told() {
    let asked = Cell::new(false);
    let draw = |state: StateId| {
        let mut view = with_settings(state);
        if state.0 == 1 && asked.get() {
            view.question = asks(1);
            view.fields = vec![Field {
                id: FieldId(6),
                zone: Zone::Question,
                ..words()
            }];
        }
        view
    };
    let mut e = behind_the_settings(&draw);
    asked.set(true);
    let told = turn(&mut e, 2, Input::Act(Act::Settings(None)), &draw);
    assert_eq!((e.state(), e.field_id()), (StateId(1), Some(FieldId(6))));
    assert!(e.edit().is_some());
    assert_eq!(waiting(&e), None);
    assert!(told.contains(&Effect::DraftLost(FIELD)));
}

/// A command in the settings makes the panel close them, and the field is gone
/// there. The bar says that it was left unchanged, and that is enough. But if
/// the panel says something else in the same breath, nobody can read it.
#[test]
fn a_word_about_a_draft_that_is_covered_at_once_is_told() {
    let gone = Cell::new(false);
    let draw = |state: StateId| {
        let mut view = with_settings(state);
        if gone.get() {
            view.fields = vec![];
        }
        view
    };
    for covered in [false, true] {
        gone.set(false);
        let mut e = behind_the_settings(&draw);
        gone.set(true);
        let mut acts = vec![Act::Settings(None)];
        if covered {
            acts.push(Act::Say(Say::Copied, Tone::Ok, None));
        }
        let told = turn_doing(&mut e, 2, command(), acts, &draw);
        assert_eq!((e.state(), waiting(&e)), (StateId(1), None));
        let said = e.message().map(|w| w.say.clone());
        assert_eq!(said == Some(Say::Unchanged(NAME)), !covered);
        assert_eq!(told.contains(&Effect::DraftLost(FIELD)), covered);
    }
}

/// The same when a countdown in the settings runs out and the clock comes so
/// late that the message is over before anybody could read it.
#[test]
fn a_word_about_a_draft_that_is_over_at_once_is_told() {
    let gone = Cell::new(false);
    let draw = |state: StateId| {
        let mut view = with_settings(state);
        if gone.get() {
            view.fields = vec![];
        }
        if state.0 == 2 {
            view.countdown = Some(Countdown {
                seconds: 1,
                in_bar: false,
            });
        }
        view
    };
    let mut e = behind_the_settings(&draw);
    gone.set(true);
    let told = turn_doing(
        &mut e,
        60_000,
        Input::Tick,
        vec![Act::Settings(None)],
        &draw,
    );
    assert_eq!((e.state(), waiting(&e)), (StateId(1), None));
    assert_eq!(e.message(), None);
    assert!(told.contains(&Effect::DraftLost(FIELD)));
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
                why: None,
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

/// What is due at the same moment as a second comes before it, also if the
/// clock comes late and several seconds are counted at once: the message that
/// ends with the countdown is gone when the panel hears that time is up.
#[test]
fn what_is_due_with_a_second_comes_first() {
    let draw = |_| counts(2, 1);
    let mut all = vec![];
    for pieces in [&[5000][..], &[1999, 5000], &[1000, 1999, 5000]] {
        let mut e = start(panel(false, false), &draw);
        let say = Act::Say(Say::Copied, Tone::Why, Some(2000));
        turn(&mut e, 0, Input::Act(say), &draw);
        assert!(e.message().is_some());
        let mut told = vec![];
        for now in pieces {
            told.append(&mut e.handle(*now, Input::Tick).effects);
        }
        assert_eq!(told, [Effect::TimeUp]);
        assert_eq!((e.awaits(), e.message()), (Awaits::Answer, None));
        all.push(e);
    }
    assert!(all.iter().all(|e| Some(e) == all.first()));
}

/// One turn has no limit of its own. Two questions count one second and two, and
/// lead to each other. A clock that comes a minute late runs through all of it,
/// and the panel hears of forty ends and draws forty times before the turn is
/// over. No limit is possible as long as it makes no difference in how many
/// pieces time arrives (`kit.time.cut`): one long piece would end fewer
/// countdowns than two short ones. For the same reason a caller may cut a late
/// moment into pieces, and then has little to do in each.
#[test]
fn a_late_clock_runs_through_a_chain_of_countdowns() {
    let draw = |state: StateId| {
        if state.0 == 1 {
            counts(1, 2)
        } else {
            counts(2, 1)
        }
    };
    let ends = |told: &[Effect]| told.iter().filter(|x| **x == Effect::TimeUp).count();
    let shows = |told: &[Effect]| {
        let show = |x: &&Effect| matches!(x, Effect::Show(_));
        told.iter().filter(show).count()
    };
    let mut late = start(panel(false, false), &draw);
    let mut in_time = late.clone();
    let told = turn(&mut late, 60_000, Input::Tick, &draw);
    assert_eq!((ends(&told), shows(&told)), (40, 40));

    let mut pieces = vec![];
    while let Some(due) = in_time.next_due().filter(|due| *due <= 60_000) {
        let mut piece = turn(&mut in_time, due, Input::Tick, &draw);
        assert!(ends(&piece) <= 1 && shows(&piece) <= 1);
        pieces.append(&mut piece);
    }
    assert_eq!(pieces, told);
    assert_eq!(in_time, late);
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
