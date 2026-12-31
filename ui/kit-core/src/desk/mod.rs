//! The convenience layer. Nothing here decides anything: it puts the engine's
//! facts into words and carries questions and answers between the engine and
//! its panel. It is not translated and not proved.

pub mod words;

use std::collections::VecDeque;

use crate::core::engine::Engine;
use crate::core::ids::{CommandId, FieldId, StateId};
use crate::core::input::{Act, Awaits, Effect, Handled, Input};
use crate::core::view::View;

/// A panel, as the engine sees it.
pub trait Host {
    /// Draws a state from the panel's record as it is now.
    fn draw(&mut self, state: StateId) -> View;

    /// Does the panel's part of an effect and gives back what it asks of the
    /// engine. The engine goes on only after that has happened. Drawings are
    /// asked for with [`Host::draw`] and do not come here.
    fn hear(&mut self, engine: &Engine, effect: &Effect) -> Vec<Act>;
}

/// Gives the engine one input at one moment and carries everything that
/// follows from it back and forth. What was due before `now` happens first.
pub fn drive<H: Host>(engine: &mut Engine, host: &mut H, now: u64, input: Input) -> Handled {
    if engine.awaits() == Awaits::Nothing && !matches!(input, Input::Tick) {
        give(engine, host, now, Input::Tick);
    }
    give(engine, host, now, input)
}

/// Draws the first state.
pub fn begin<H: Host>(engine: &mut Engine, host: &mut H, now: u64) {
    if let Awaits::Drawing(state) = engine.awaits() {
        let input = drawn(host, state);
        give(engine, host, now, input);
    }
}

/// The names that two fields of a drawing share, or two commands. A drawing
/// must have none: the engine finds things by their names, and three of its
/// contracts take the names to differ.
pub fn repeated(view: &View) -> (Vec<FieldId>, Vec<CommandId>) {
    let fields = view.fields.iter().map(|f| f.id);
    let commands = view.commands.iter().map(|c| c.id);
    (twice(fields), twice(commands))
}

/// The names that come up more than once.
fn twice<T: Copy + PartialEq>(names: impl Iterator<Item = T>) -> Vec<T> {
    let (mut seen, mut twice) = (Vec::new(), Vec::new());
    for name in names {
        if !seen.contains(&name) {
            seen.push(name);
        } else if !twice.contains(&name) {
            twice.push(name);
        }
    }
    twice
}

/// The panel's drawing, for the engine. A build with debug assertions, as every
/// test is, stops at one that gives a name twice.
fn drawn<H: Host>(host: &mut H, state: StateId) -> Input {
    let view = host.draw(state);
    if cfg!(debug_assertions) {
        let (fields, commands) = repeated(&view);
        assert!(
            fields.is_empty() && commands.is_empty(),
            "the drawing of {state:?} gives a name twice: {fields:?} {commands:?}"
        );
    }
    Input::Drawn(Box::new(view))
}

/// One input with all that follows.
fn give<H: Host>(engine: &mut Engine, host: &mut H, now: u64, input: Input) -> Handled {
    let mut handled = None;
    // What the panel still wants to ask, one list for every effect that waits
    // for an answer, and one for later.
    let mut answers: Vec<VecDeque<Act>> = Vec::new();
    let mut later: VecDeque<Act> = VecDeque::new();
    let mut next = Some(input);
    while let Some(input) = next {
        let out = engine.handle(now, input);
        handled.get_or_insert(out.handled);
        for effect in &out.effects {
            if matches!(effect, Effect::Show(_)) {
                continue;
            }
            let acts = host.hear(engine, effect);
            if effect.needs_answer() {
                answers.push(acts.into());
            } else {
                later.extend(acts);
            }
        }
        next = match out.awaits {
            Awaits::Drawing(state) => Some(drawn(host, state)),
            Awaits::Answer => match answers.last_mut().and_then(VecDeque::pop_front) {
                Some(act) => Some(Input::Act(act)),
                None => {
                    answers.pop();
                    Some(Input::Answered)
                }
            },
            Awaits::Nothing => later.pop_front().map(Input::Act),
        };
    }
    handled.unwrap_or(Handled::Used)
}
