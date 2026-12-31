//! What must hold whatever happens. Random but repeatable steps, with a
//! generator of our own, on the made-up garden panel and on views that no
//! sensible panel would draw.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod garden;
use garden::*;

use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::*;
use kit_core::core::ids::*;
use kit_core::core::input::*;
use kit_core::core::memory::Carried;
use kit_core::core::ruler::Point;
use kit_core::core::say::{Say, Tone};
use kit_core::core::text::Selection;
use kit_core::core::view::*;
use kit_core::desk::words::letters;

/// SplitMix64.
fn next(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *seed;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}
fn below(seed: &mut u64, n: u64) -> u64 {
    next(seed) % n
}
fn one_in(seed: &mut u64, n: u64) -> bool {
    below(seed, n) == 0
}
fn of<T: Copy>(seed: &mut u64, list: &[T]) -> T {
    list[below(seed, list.len() as u64) as usize]
}

const WILD: [i64; 9] = [0, 1, -1, 7, 60, 100, 99_999, i64::MAX, i64::MIN];

fn any_field(s: &mut u64) -> FieldId {
    FieldId(below(s, FIELDS.len() as u64 + 1) as u32)
}

fn any_value(s: &mut u64) -> Value {
    let n = of(s, &WILD);
    match below(s, 8) {
        0 => Value::Switch(n > 0),
        1 => Value::Pick((n != 0).then_some(OptionId(below(s, 6) as u32))),
        2 => Value::Amount(n),
        3 => Value::Number((n != 0).then_some(n)),
        4 => Value::Pair(n, of(s, &WILD)),
        5 => Value::Address([Some(n as u32), None, Some(3), Some(300), Some(24)]),
        6 => Value::Words(letters("some words")),
        _ => Value::Own(letters("5")),
    }
}

fn any_selection(s: &mut u64) -> Selection {
    let start = below(s, 6) as usize;
    let end = if one_in(s, 20) {
        usize::MAX
    } else {
        start + below(s, 4) as usize
    };
    Selection {
        start,
        end,
        backward: one_in(s, 3),
    }
}

fn any_press(s: &mut u64) -> Press {
    let key = match below(s, 24) {
        0 | 1 => Key::Enter,
        2 | 3 => Key::Escape,
        4 | 5 => Key::Tab,
        6 => Key::Backspace,
        7 => Key::Delete,
        8 | 9 => Key::Up,
        10 | 11 => Key::Down,
        12 | 13 => Key::Left,
        14 | 15 => Key::Right,
        16 => Key::Home,
        17 => Key::End,
        18 => of(s, &[Key::PageUp, Key::PageDown, Key::Modifier, Key::Other]),
        19 => Key::F(below(s, 13) as u8),
        20 => Key::Char(u32::from(b'0') + below(s, 10) as u32),
        21 => Key::Char(of(s, &[0x20, 0x2e, 0x2f, 0x2d, u32::MAX])),
        _ => Key::Char(u32::from(b'a') + below(s, 26) as u32),
    };
    let m = below(s, 12);
    Press {
        key,
        shift: m == 0,
        ctrl: m == 1,
        alt: m == 2 || m == 3,
        meta: m == 4,
    }
}

fn any_grip(s: &mut u64) -> Grip {
    Grip {
        point: Point {
            x: below(s, 300) as i32 - 50,
            width: if one_in(s, 15) { 0 } else { 200 },
        },
        y: 0,
        beyond: of(s, &[0, 10, 61, u32::MAX]),
        picture: one_in(s, 5),
    }
}

/// Something the panel itself may ask at any time.
fn any_act(s: &mut u64) -> Act {
    let place = StateId(below(s, 17) as u32);
    match below(s, 14) {
        0 | 1 => Act::Go(Goto::State(place)),
        2 => Act::Go(Goto::Back),
        3 => Act::Show(place),
        4 => Act::Say(
            Say::Own(Label(1)),
            of(s, &[Tone::Ok, Tone::Why, Tone::Err]),
            None,
        ),
        5 => Act::Fold(one_in(s, 2)),
        6 => Act::Edit(any_field(s), one_in(s, 2)),
        7 => Act::Save,
        8 => Act::Tab(TabId(below(s, 7) as u32)),
        9 => Act::Settings(one_in(s, 2).then(|| TabId(below(s, 7) as u32))),
        10 => Act::Settle(one_in(s, 2).then_some(Say::UpToDate), None),
        11 => Act::Sleep(CommandId(below(s, 21) as u32), one_in(s, 2)),
        12 => Act::Keep(RowId(below(s, 6) as u32)),
        _ => Act::Again,
    }
}

/// Something the panel may ask that changes values or drafts by itself.
fn any_strong_act(s: &mut u64) -> Act {
    let f = any_field(s);
    match below(s, 9) {
        0 => Act::Put(f, any_value(s)),
        1 => Act::Set(f, any_value(s)),
        2 => Act::Remember(RowId(below(s, 6) as u32), f, any_value(s)),
        3 => Act::Wrong(f, one_in(s, 2)),
        4 => Act::Failed(
            f,
            one_in(s, 2).then(|| Failed {
                says: None,
                wanted: Some(any_value(s)),
                theirs: one_in(s, 2).then(|| any_value(s)),
            }),
        ),
        5 => Act::Forget,
        6 => Act::Context(one_in(s, 2).then_some(7)),
        7 => Act::Hold(f, of(s, &[0, 1, 4, u32::MAX])),
        _ => Act::Reset,
    }
}

/// What a user can do.
fn any_user_input(s: &mut u64) -> Input {
    match below(s, 20) {
        0 => Input::Press(Target::Command(CommandId(below(s, 22) as u32))),
        1 => Input::Press(Target::Tab(TabId(below(s, 7) as u32))),
        2 => Input::Press(Target::Row(RowId(below(s, 6) as u32))),
        3 | 4 => {
            let option = OptionId(below(s, 6) as u32);
            let part = Spot::Part(below(s, 6) as u32);
            let spots = [
                Spot::Whole,
                Spot::Less,
                Spot::More,
                Spot::Option(option),
                part,
            ];
            Input::Press(Target::Field(any_field(s), of(s, &spots)))
        }
        5 => Input::Point(Some(Pointed::Field(any_field(s)))),
        6 => Input::Point(None),
        7 => Input::DragStart(any_field(s), any_grip(s)),
        8 => Input::DragMove(any_grip(s)),
        9 => Input::DragEnd,
        10 => Input::IntoSearch,
        11 => Input::Chosen(any_selection(s)),
        12 => Input::Alt(one_in(s, 2)),
        13 => Input::Press(Target::Tick(RowId(1))),
        _ => Input::Key(any_press(s)),
    }
}

/// Draws a view in ways that are odd but allowed.
fn odd(view: &mut View, g: &mut Garden) {
    let s = &mut g.seed;
    for f in &mut view.fields {
        f.off |= one_in(s, 12);
        f.acts |= one_in(s, 15);
        f.view_only |= one_in(s, 15);
        f.mixed |= one_in(s, 10);
        f.secret |= one_in(s, 15);
        f.marked_wrong |= one_in(s, 15);
        f.saving |= one_in(s, 20);
        f.first |= one_in(s, 20);
        f.leads_to = one_in(s, 25)
            .then(|| StateId(below(s, 17) as u32))
            .or(f.leads_to);
        f.wait = one_in(s, 15).then_some(Label(1)).or(f.wait);
    }
    for c in &mut view.commands {
        c.asleep |= one_in(s, 10);
    }
    for r in &mut view.rows {
        r.allowed &= !one_in(s, 12);
        r.leads_to = r.leads_to.filter(|_| !one_in(s, 6));
    }
    if one_in(s, 25) {
        view.rows.clear();
    }
    if one_in(s, 20) {
        view.selected = Some(RowId(99));
    }
    if one_in(s, 20) {
        view.start_on = Some(any_field(s));
    }
}

/// One random step. True if the user has thrown the draft away on purpose, or
/// the panel has changed values by itself.
fn step(desk: &mut Desk, s: &mut u64) -> bool {
    match below(s, 40) {
        0..4 => {
            desk.now += of(s, &[1, 30, 79, 200, 449, 450, 1000, 2600, 5000]);
            desk.input(Input::Tick);
            false
        }
        4 => {
            desk.act(any_act(s));
            false
        }
        5 => {
            desk.act(any_strong_act(s));
            true
        }
        6..22 => {
            let input = any_user_input(s);
            let away = desk.engine.gesture().is_some_and(|g| g.away);
            let dropped = matches!(input, Input::DragEnd) && away;
            if let Input::Key(p) = input {
                desk.key(p);
                return p.key == Key::Escape;
            }
            desk.input(input);
            dropped
        }
        _ => {
            let p = any_press(s);
            desk.key(p);
            // Tab on a field that does something drops it, and z drops a
            // failed save.
            p.key == Key::Escape
        }
    }
}

fn panel_for(s: &mut u64) -> Desk {
    let names = &STATES[..17];
    let name = of(s, names);
    let mut desk = Desk::with(name, one_in(s, 2));
    desk.garden.seed = next(s);
    if one_in(s, 2) {
        desk.garden.spoil = Some(odd);
    }
    desk
}

/// Runs a check after every step of many random runs.
fn walk(runs: u64, steps: u64, mut check: impl FnMut(&Desk, &Desk, bool) -> Result<(), String>) {
    // KIT_SEED tries other steps than the usual ones.
    let more = std::env::var("KIT_SEED").map_or(0, |v| v.parse().unwrap());
    for run in more..more + runs {
        let mut s = run.wrapping_mul(7919).wrapping_add(17);
        let mut desk = panel_for(&mut s);
        for n in 0..steps {
            let before = desk.clone();
            desk.garden.heard.clear();
            let on_purpose = step(&mut desk, &mut s);
            if let Err(why) = check(&before, &desk, on_purpose) {
                panic!(
                    "run {run}, step {n}: {why}\nlast: {:?}\nbefore: {} at {} edit {}\nafter: {} at {} edit {}\nheard: {:?}\nbar: {}",
                    desk.last,
                    before.state(),
                    before.fact("at"),
                    before.fact("edit"),
                    desk.state(),
                    desk.fact("at"),
                    desk.fact("edit"),
                    desk.garden.heard,
                    desk.bar()
                );
            }
        }
    }
}

fn so(what: bool, why: &str) -> Result<(), String> {
    if what { Ok(()) } else { Err(why.into()) }
}

/// Is a field of a view drawn as the engine would let Tab or the hand use it?
fn field_of(e: &Engine) -> Option<&Field> {
    e.field_place().and_then(|i| e.view().fields.get(i))
}

#[test]
fn the_marker_is_on_one_real_thing() {
    walk(600, 200, |_, after, _| {
        let e = &after.engine;
        so(e.awaits() == Awaits::Nothing, "the engine is stuck")?;
        match e.focus() {
            Focus::Field => {
                if e.field_place().is_some() {
                    so(field_of(e).is_some(), "the marked field does not exist")?;
                }
            }
            _ => {
                so(
                    e.field_place().is_none(),
                    "a field is marked beside the marker",
                )?;
                so(e.edit().is_none(), "an edit is open away from the marker")?;
            }
        }
        if e.edit().is_some() {
            let f = field_of(e).ok_or("an edit without a field")?;
            so(!f.control.is_switch(), "a switch is being edited")?;
        }
        if e.focus() == Focus::Search {
            so(
                e.view().search.is_some(),
                "the marker is in a search that is not there",
            )?;
            so(!e.asks(), "the marker is under a question")?;
        }
        if let Some(id) = e.selected() {
            so(
                e.view().row_place(id).is_some(),
                "the selected row does not exist",
            )?;
        }
        Ok(())
    });
}

/// Can the thing that has the marker be seen and used?
fn is_in_sight(e: &Engine) -> bool {
    match e.focus() {
        Focus::Search => e.search_open(),
        Focus::List => !e.asks(),
        Focus::Field => match e.field_place() {
            Some(i) => e.field_seen(i),
            None => true,
        },
    }
}

/// What the user does never takes the marker out of sight.
#[test]
fn the_user_never_loses_the_marker() {
    walk(600, 200, |before, after, _| {
        // A panel may ask for a field that cannot be seen, or fold its page
        // while a field on it is edited, or change the tab under a
        // question: question 10.
        let by_panel = matches!(after.last, Some(Input::Act(_)))
            || after.engine.view().start_on.is_some()
            || before.engine.asks();
        // A search that closes the settings or "nothing found" goes on behind
        // them, even if the search box there is asleep: question 16.
        let typed =
            before.engine.state() != after.engine.state() && after.engine.focus() == Focus::Search;
        so(
            by_panel || typed || !is_in_sight(&before.engine) || is_in_sight(&after.engine),
            "the marker is out of sight",
        )
    });
}

/// Every key that moves the marker to a field moves it to one that can be
/// seen and used. (A panel can fold its page away while the marker is on it,
/// question 10, so this is asked of the moves only.)
#[test]
fn tab_goes_to_fields_that_can_be_used() {
    walk(600, 200, |before, after, _| {
        for (e, forward) in [(&before.engine, true), (&after.engine, false)] {
            if let Some(i) = e.step(forward) {
                so(
                    e.is_stop(i),
                    "Tab would go to a field that is asleep or out of sight",
                )?;
            } else {
                let free = |i: &usize| !e.view().fields[*i].saving;
                so(
                    !e.stops().iter().any(free),
                    "Tab finds nothing although there is a field",
                )?;
            }
        }
        Ok(())
    });
}

#[test]
fn values_stay_inside_their_limits() {
    walk(400, 200, |_, after, _| {
        for f in &after.engine.view().fields {
            match &f.control {
                Control::Slider {
                    value, min, max, ..
                } => {
                    so(min <= value && value <= max, "a slider beyond its limits")?;
                }
                Control::Pick {
                    options,
                    chosen: Some(c),
                    ..
                } => {
                    so(options.iter().any(|o| o.id == *c), "a choice of nothing")?;
                }
                Control::Words { text, chosen, .. } => {
                    so(
                        chosen.start <= chosen.end && chosen.end <= text.len(),
                        "a caret outside",
                    )?;
                }
                Control::Address { held, .. } => so(*held <= 4, "no such part")?,
                _ => {}
            }
        }
        let (text, chosen) = after.engine.search();
        so(
            chosen.start <= chosen.end && chosen.end <= text.len(),
            "the search's caret outside",
        )
    });
}

/// Does the bar say, or will it say, that this field was left unchanged?
fn is_told(e: &Engine, id: FieldId, name: Label) -> bool {
    let tells = |say: &Say| {
        matches!(say, Say::Unchanged(n) if *n == name)
            || matches!(say, Say::Saved { after: Some(n), .. } if *n == name)
            || matches!(say, Say::Became { after: Some(n), .. } if *n == name)
    };
    let kept = e
        .message()
        .is_some_and(|w| tells(&w.say) || w.left.is_some_and(|l| l.field == id));
    kept || e.held_back().is_some_and(tells)
}

/// Every edit that waits behind something.
fn waiting(e: &Engine) -> impl Iterator<Item = &Carried> {
    let memory = e.memory();
    let log = memory.log.as_ref().and_then(|b| b.open.as_ref());
    let all = e.carried().into_iter().chain(&memory.settings.open);
    all.chain(log)
}

/// The rule of the design: never throw a draft away without a word. Where the
/// original breaks it, the panel at least hears `DraftLost`.
#[test]
fn a_draft_is_never_lost_in_silence() {
    walk(1200, 200, |before, after, on_purpose| {
        let (was, is) = (&before.engine, &after.engine);
        if on_purpose {
            return Ok(());
        }
        let open = match field_of(was) {
            // Several different values that nobody has touched are no draft.
            Some(f) if was.is_changed() && !was.asks() && !f.mixed => {
                Some((f.id, f.name, f.control.value()))
            }
            _ => None,
        };
        let kept = waiting(was).filter(|c| c.draft != c.before && !c.mixed);
        let kept = kept.map(|c| (c.field, c.name, c.draft.clone()));
        // A value that was refused and is still shown counts as a draft.
        let refused = was.view().fields.iter().enumerate().filter(|(i, f)| {
            f.good.is_some() && f.zone != Zone::Question && was.field_place() != Some(*i)
        });
        let refused = refused.map(|(_, f)| (f.id, f.name, f.control.value()));
        for (id, name, draft) in open.into_iter().chain(kept).chain(refused) {
            let shown = is
                .view()
                .fields
                .iter()
                .any(|f| f.id == id && f.good.is_some() && f.control.value() == draft);
            let still_open = is.edit().is_some() && is.field_id() == Some(id);
            let carried = waiting(is).any(|c| c.field == id);
            let heard = after.garden.heard.iter().any(|e| match e {
                Effect::Save(f, _) | Effect::Invalid(f) | Effect::DraftLost(f) => *f == id,
                // The hand or a key has put the old value back.
                Effect::Changed(f, v) => *f == id && *v != draft,
                _ => false,
            });
            so(
                still_open || carried || shown || heard || is_told(is, id, name),
                &format!("the draft of {} is gone", FIELDS[id.0 as usize]),
            )?;
        }
        Ok(())
    });
}

/// The commands that were run, as they stood before.
fn commands_run<'a>(before: &'a Desk, after: &Desk) -> Vec<&'a Command> {
    let all = &before.engine.view().commands;
    let heard = after.garden.heard.iter();
    heard
        .filter_map(|e| match e {
            Effect::Command { id, .. } => all.iter().find(|c| c.id == *id),
            _ => None,
        })
        .collect()
}

/// A command that sleeps is never run, a question keeps its keys, and a
/// letter whose command is only on the folded page needs two presses.
#[test]
fn commands_run_only_when_they_may() {
    let (mut by_key, mut folded) = (0, 0);
    walk(1200, 200, |before, after, _| {
        let e = &before.engine;
        let narrow = e.is_shut() && e.view().has_page && !e.asks();
        let Some(Input::Key(p)) = after.last else {
            for c in commands_run(before, after) {
                so(!c.asleep, "a sleeping command ran")?;
            }
            return Ok(());
        };
        // The first press opens the page.
        if narrow && p.alt && matches!(p.key, Key::Char(_)) && !after.engine.is_shut() {
            folded += 1;
        }
        for c in commands_run(before, after) {
            by_key += 1;
            so(!c.asleep, "a sleeping command ran")?;
            so(
                !e.asks() || c.place == Place::Question,
                "a key reached behind the question",
            )?;
            let page = matches!(c.place, Place::Page | Place::Tab(_));
            if narrow && page && (p.alt || p.ctrl) && matches!(p.key, Key::Char(_)) {
                so(c.primary || c.direct, "one press ran a folded command")?;
            }
        }
        Ok(())
    });
    assert!(
        by_key > 1000 && folded > 10,
        "{by_key} runs, {folded} folded"
    );
}

/// Esc brings the value back that the edit began with, and saves nothing.
#[test]
fn esc_brings_the_old_value_back() {
    let mut seen = 0;
    walk(1200, 200, |before, after, _| {
        let (was, is) = (&before.engine, &after.engine);
        let Some(Input::Key(p)) = after.last else {
            return Ok(());
        };
        let (Some(edit), Some(place)) = (was.edit(), was.field_place()) else {
            return Ok(());
        };
        if p.key != Key::Escape || p.alt || p.ctrl || was.asks() {
            return Ok(());
        }
        seen += 1;
        let saved = after.garden.heard.iter();
        let mut saved = saved.filter(|e| matches!(e, Effect::Save(..)));
        so(saved.next().is_none(), "Esc has saved something")?;
        so(is.edit().is_none(), "the edit is still open")?;
        so(is.state() == was.state(), "Esc went somewhere")?;
        let old = edit.mixed.as_ref().unwrap_or(&edit.before);
        let now = is.view().fields[place].control.value();
        so(now == *old, "the old value did not come back")
    });
    assert!(seen > 200, "Esc was pressed {seen} times");
}

/// What the user does saves no value that its field refuses.
#[test]
fn no_wrong_value_is_saved() {
    let mut seen = 0;
    walk(1200, 200, |before, after, _| {
        for e in &after.garden.heard {
            let Effect::Save(id, value) = e else {
                continue;
            };
            let fields = before.engine.view().fields.iter();
            for f in fields.filter(|f| f.id == *id) {
                let mut control = f.control.clone();
                control.put(value.clone());
                seen += 1;
                so(!control.wrong(), "a wrong value was saved")?;
            }
        }
        Ok(())
    });
    assert!(seen > 500, "{seen} saves");
}

/// Why something was refused is said before anything else, except that a
/// question first names a wrong value and a countdown keeps the bar.
#[test]
fn a_refusal_is_said_first() {
    let mut seen = 0;
    walk(1200, 200, |_, after, _| {
        let e = &after.engine;
        let Some(w) = e.message().filter(|w| w.tone == Tone::Why) else {
            return Ok(());
        };
        if e.asks() || e.view().countdown.is_some() || e.view().bar.told {
            return Ok(());
        }
        seen += 1;
        so(e.line().say == w.say, "something else is said")
    });
    assert!(seen > 1000, "{seen} refusals");
}

/// Time may come in one piece or in several.
#[test]
fn time_can_be_cut_anywhere() {
    for run in 0..1500 {
        let mut s = run * 31 + 5;
        let mut desk = panel_for(&mut s);
        for _ in 0..60 {
            step(&mut desk, &mut s);
        }
        let (mut once, mut twice) = (desk.clone(), desk);
        let (a, b) = (below(&mut s, 3000), below(&mut s, 3000));
        once.now += a + b;
        once.input(Input::Tick);
        twice.now += a;
        twice.input(Input::Tick);
        twice.now += b;
        twice.input(Input::Tick);
        assert_eq!(once.engine.line(), twice.engine.line(), "run {run}");
        assert_eq!(once.engine.view(), twice.engine.view(), "run {run}");
        assert_eq!(once.engine.memory(), twice.engine.memory(), "run {run}");
        assert_eq!(once.garden.heard, twice.garden.heard, "run {run}");
        assert_eq!(once.engine, twice.engine, "run {run}");
    }
}

/// A field waits only while it is saved, and in the end every save is done.
#[test]
fn every_save_comes_to_an_end() {
    let count = |e: &Engine, what: fn(&Field) -> bool| {
        let fields = e.view().fields.iter();
        fields.filter(|f| what(f)).count()
    };
    let mut queued = 0;
    let mut stale = false;
    walk(1500, 40, |_, desk, _| {
        // The saves are forgotten, or the fields belong to something else now;
        // the next drawing shows it.
        let heard = &desk.garden.heard;
        if heard.iter().any(|e| matches!(e, Effect::IsShown { .. })) {
            stale = false;
        }
        stale |= matches!(desk.last, Some(Input::Act(Act::Reset | Act::Context(_))));
        // The odd panel draws fields that are being saved all by itself.
        if stale || desk.garden.spoil.is_some() {
            return Ok(());
        }
        let waits = count(&desk.engine, |f| f.waits);
        queued += waits;
        so(
            count(&desk.engine, |f| f.waits && !f.saving) == 0,
            "a field waits without a save",
        )?;
        // Nothing that is due is left behind, and a `single` panel's saves do
        // not run at the same time.
        let busy = &desk.engine.memory().busy;
        for (i, b) in busy.iter().enumerate() {
            so(b.until > desk.now, "a save is due and not done")?;
            for c in &busy[i + 1..] {
                let apart = b.until <= c.queued_until || c.until <= b.queued_until;
                so(apart || !desk.engine.panel().single, "two saves at once")?;
            }
        }
        let mut desk = desk.clone();
        desk.now += 1_000_000;
        desk.input(Input::Tick);
        so(count(&desk.engine, |f| f.saving) == 0, "a save never ends")
    });
    assert!(queued > 20, "only {queued} saves had to wait");
}

/// A host that keeps to nothing: any input at any time, and drawings that are
/// not of the state that was asked for. Nothing panics, nothing runs for
/// ever, and the engine says truly what it waits for.
#[test]
fn a_careless_host_breaks_nothing() {
    for run in 0..800 {
        let mut s = run * 101 + 3;
        let mut garden = Garden::new(one_in(&mut s, 8));
        garden.seed = next(&mut s);
        garden.spoil = Some(odd);
        let mut engine = Engine::new(garden.panel());
        for n in 0..300 {
            let input = match below(&mut s, 10) {
                0..3 => {
                    let any = StateId(below(&mut s, 17) as u32);
                    Input::Drawn(Box::new(kit_core::desk::Host::draw(&mut garden, any)))
                }
                3..6 => Input::Answered,
                6 => Input::Act(any_act(&mut s)),
                7 => Input::Act(any_strong_act(&mut s)),
                8 => Input::Tick,
                _ => any_user_input(&mut s),
            };
            // The clock may even run backwards.
            let now = if one_in(&mut s, 30) {
                u64::MAX - below(&mut s, 9)
            } else {
                n * 50
            };
            let before = engine.clone();
            let waited = engine.awaits();
            let out = engine.handle(now, input.clone());
            assert_eq!(out.awaits, engine.awaits());
            let expected = match (waited, &input) {
                (Awaits::Drawing(_), Input::Drawn(_)) => true,
                (Awaits::Drawing(_), _) => false,
                (_, Input::Act(_)) => true,
                (Awaits::Answer, Input::Answered) => true,
                (Awaits::Answer, _) => false,
                (Awaits::Nothing, _) => true,
            };
            assert_eq!(
                out.handled != Handled::NotNow,
                expected,
                "run {run}, step {n}"
            );
            if !expected {
                assert!(out.effects.is_empty());
                // But for the clock nothing at all has changed.
                let mut still = before.clone();
                still.handle(0, input.clone());
                assert_eq!(still, before);
                assert_eq!(before.view(), engine.view());
                assert_eq!(before.memory(), engine.memory());
                assert_eq!(before.line(), engine.line());
                assert_eq!(before.focus(), engine.focus());
            }
            // It stops exactly behind an effect that asks for an answer, and
            // behind a wish for a drawing.
            let asking = |e: &Effect| e.needs_answer() || matches!(e, Effect::Show(_));
            let asked: Vec<usize> = (0..out.effects.len())
                .filter(|i| asking(&out.effects[*i]))
                .collect();
            if expected {
                match out.awaits {
                    Awaits::Nothing => assert!(asked.is_empty(), "{:?}", out.effects),
                    Awaits::Answer if !asked.is_empty() => {
                        assert!(
                            out.effects.last().is_some_and(Effect::needs_answer),
                            "{:?}",
                            out.effects
                        );
                    }
                    Awaits::Drawing(state) if !asked.is_empty() => {
                        assert_eq!(out.effects.last(), Some(&Effect::Show(state)));
                    }
                    _ => {}
                }
                assert!(asked.len() <= 1, "{:?}", out.effects);
            }
        }
    }
}
