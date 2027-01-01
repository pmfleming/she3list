//! Three contracts that the engine does not keep, each with the shortest case
//! that breaks it. The tests say what the engine does today, as the original
//! does; when one of them fails, the engine has changed, and the contract
//! named beside it may be true.

use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::{Control, Field, Value, Wording, Zone};
use kit_core::core::ids::{CommandId, FieldId, Label, StateId};
use kit_core::core::input::{Awaits, Effect, Input, Key, Press, Spot, Target};
use kit_core::core::say::Tone;
use kit_core::core::text::Selection;
use kit_core::core::view::{
    Bar, Chord, Command, Countdown, Goto, Homes, Look, Panel, Place, Question, Role, SearchBox,
    Shape, StateFacts, View,
};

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

/// `kit.draft.not_lost`: a draft waits behind the log. A command leads out of
/// the log to a third state, and F1 there opens the log once more. The draft is
/// gone, and neither the panel nor the bar tells of it.
#[test]
fn a_draft_behind_the_log_is_lost_when_the_log_opens_again() {
    let draw = |state: StateId| {
        let mut view = empty();
        match state.0 {
            1 => view.fields = vec![words()],
            2 => view.commands = vec![leads_to(3)],
            _ => {}
        }
        view
    };
    let log = || {
        Input::Key(Press {
            key: Key::F(1),
            alt: false,
            ctrl: false,
            shift: false,
            meta: false,
        })
    };
    let mut e = start(panel(true, false), &draw);
    let field = Input::Press(Target::Field(FIELD, Spot::Whole));
    turn(&mut e, 1, field, &draw);
    let typed = Input::Typed {
        text: vec![66],
        chosen: END,
    };
    turn(&mut e, 2, typed, &draw);
    turn(&mut e, 3, log(), &draw);
    let draft = |e: &Engine| e.carried().map(|c| (c.field, c.draft.clone()));
    let kept = Some((FIELD, Value::Words(vec![66])));
    assert_eq!((e.state(), draft(&e)), (StateId(2), kept.clone()));
    let out = Input::Press(Target::Command(COMMAND));
    turn(&mut e, 4, out, &draw);
    assert_eq!((e.state(), draft(&e)), (StateId(3), kept));

    let told = turn(&mut e, 5, log(), &draw);
    assert_eq!((e.state(), draft(&e)), (StateId(2), None));
    assert!(!told.contains(&Effect::DraftLost(FIELD)));
    assert!(e.message().is_none() && e.held_back().is_none());
}

/// `kit.focus.in_sight`: a command leads to the same state, and there the
/// search box now sleeps. The marker stays in a search that is not open.
#[test]
fn the_marker_stays_in_a_search_that_fell_asleep() {
    let draw = |asleep| {
        let mut view = empty();
        view.search = Some(SearchBox {
            asleep,
            why: None,
            text: vec![],
        });
        view.commands = vec![leads_to(1)];
        view
    };
    let mut e = start(panel(false, true), &|_| draw(false));
    assert!(e.focus() == Focus::Search && e.search_open());
    let command = Input::Press(Target::Command(COMMAND));
    turn(&mut e, 1, command, &|_| draw(true));
    assert_eq!(e.state(), StateId(1));
    assert!(e.focus() == Focus::Search && !e.search_open());
}

/// `kit.time.cut`: a question counts one second and then leads to one that
/// counts a hundred. The second count starts when its drawing arrives, and that
/// is the end of the piece of time in which the first one ran out.
#[test]
fn a_countdown_after_a_countdown_starts_at_the_end_of_the_piece() {
    let draw = |state: StateId| {
        let (seconds, next) = if state.0 == 1 { (1, 2) } else { (100, 1) };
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
    };
    let mut once = start(panel(false, false), &draw);
    let mut twice = start(panel(false, false), &draw);
    turn(&mut once, 3000, Input::Tick, &draw);
    turn(&mut twice, 1500, Input::Tick, &draw);
    turn(&mut twice, 3000, Input::Tick, &draw);
    assert_eq!((once.state(), twice.state()), (StateId(2), StateId(2)));
    assert_eq!(
        (once.seconds_left(), twice.seconds_left()),
        (Some(100), Some(99))
    );
}
