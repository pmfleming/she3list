//! What the next press on a button is meant for.
//!
//! The same as [`Meant`] for the hand. Whoever moves the pointer to a button has read what it
//! does. When news changes that before the press comes, the press would do something else: the
//! battery is taken out, another row is chosen, and the large button that said "Use Balanced"
//! locks the computer.
//!
//! So for [`STILL_MS`] after such a change the first press on that button does nothing, and the
//! line says why, see [`Looks::lost`](crate::Looks::lost). A second press acts, and so does one
//! that comes later. What counts is what a press asks for, as
//! [`Looks::asks`](crate::Looks::asks) says it, and not the words on the button.
//!
//! No press is kept
//!
//! * on a button that asks for nothing that matters by now, whatever it did before;
//! * after a change by the owner, who chose another row, say, and knows what comes of it;
//! * if nobody can have read what the button did before, for it slept, was not seen, or had
//!   been there for less than [`STILL_MS`] and was not pressed;
//! * if the button does again what it did before.

use kit_core::core::engine::Engine;
use kit_core::core::ids::CommandId;
use kit_core::core::view::{Command, Place, Role};

use crate::meant::{By, Meant, STILL_MS};

/// Which button it is for somebody who looks at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seat {
    /// The large one, whatever command it has: that of the page or that of a question.
    Main,
    /// The one of this command.
    Of(CommandId),
}

/// What a press on it does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Does {
    /// Nothing: it sleeps, or is not seen.
    Nothing,
    /// A question lies over it.
    Covered,
    /// It runs this command, which asks for this.
    Runs(CommandId, String),
}

/// A button, and what is known of it.
struct Button {
    seat: Seat,
    /// What the owner knows that it does.
    known: Does,
    /// What it does, and since when.
    does: Does,
    since: u64,
    /// News changed it then, and nobody has pressed it since.
    changed: Option<u64>,
}

/// All buttons that there were since the panel was opened.
#[derive(Default)]
pub(crate) struct Buttons(Vec<Button>);

impl Buttons {
    /// Something came in, and the engine has these buttons now. `asks` is
    /// [`Looks::asks`](crate::Looks::asks).
    pub fn after(&mut self, by: By, now: u64, engine: &Engine, asks: impl Fn(Meant) -> String) {
        if by == By::Opening {
            self.0.clear();
        }
        let does = |command: &Command| match command.place {
            _ if command.asleep => Does::Nothing,
            Place::Question => Does::Runs(command.id, asks(Meant::Button(command.id))),
            _ if engine.asks() => Does::Covered,
            Place::Page | Place::Tab(_) if !engine.page_seen() => Does::Nothing,
            _ => Does::Runs(command.id, asks(Meant::Button(command.id))),
        };
        let commands = engine.view().commands.iter();
        let mut there: Vec<_> = commands
            .filter_map(|it| Some((seat(it, engine)?, does(it))))
            .collect();
        for button in &self.0 {
            if !there.iter().any(|it| it.0 == button.seat) {
                there.push((button.seat, Does::Nothing));
            }
        }
        for (seat, does) in there {
            match self.0.iter_mut().find(|it| it.seat == seat) {
                Some(button) => button.after(by, now, does),
                None => self.0.push(Button {
                    seat,
                    known: match by {
                        By::Hand | By::Name | By::Key => does.clone(),
                        By::Opening | By::Others => Does::Nothing,
                    },
                    does,
                    since: now,
                    changed: None,
                }),
            }
        }
    }

    /// Was a press on this command meant for something else that its button did?
    pub fn is_late(&self, now: u64, id: CommandId, engine: &Engine) -> bool {
        let button = self.of(id, engine).and_then(|at| self.0.get(at));
        button.is_some_and(|it| {
            let matters = matches!(&it.does, Does::Runs(_, asks) if !asks.is_empty());
            let changed = it.changed.map(|at| at.saturating_add(STILL_MS));
            matters && changed.is_some_and(|until| now < until)
        })
    }

    /// It was pressed, and the press was kept or not. Whoever presses it again means what it
    /// does now. While it slept it only said why, and may have been meant for what it did before.
    pub fn pressed(&mut self, id: CommandId, engine: &Engine) {
        let button = self.of(id, engine).and_then(|at| self.0.get_mut(at));
        if let Some(button) = button.filter(|it| it.does != Does::Nothing) {
            button.knows();
        }
    }

    fn of(&self, id: CommandId, engine: &Engine) -> Option<usize> {
        let view = engine.view();
        let seat = seat(view.commands.get(view.command_place(id)?)?, engine)?;
        self.0.iter().position(|it| it.seat == seat)
    }
}

impl Button {
    fn after(&mut self, by: By, now: u64, does: Does) {
        if self.does == does {
            return;
        }
        if now >= self.since.saturating_add(STILL_MS) {
            self.known = self.does.clone();
        }
        (self.does, self.since) = (does, now);
        match by {
            By::Hand | By::Name | By::Key => self.knows(),
            By::Opening | By::Others => {
                let other = self.known != Does::Nothing && self.known != self.does;
                self.changed = other.then_some(now);
            }
        }
    }

    /// The owner knows what it does.
    fn knows(&mut self) {
        self.known = self.does.clone();
        self.changed = None;
    }
}

/// Where a command stands. The large button of the page is nowhere while a question with one
/// of its own lies over it.
fn seat(command: &Command, engine: &Engine) -> Option<Seat> {
    if !command.primary {
        return Some(Seat::Of(command.id));
    }
    let asked = |it: &Command| it.place == Place::Question && it.primary;
    let covered = engine.view().commands.iter().any(asked) && !asked(command);
    (!covered).then_some(Seat::Main)
}

/// What a press on this button asks for, for a panel that does not say it itself. On a page or
/// in a question that is about the chosen row. What only changes what is seen asks for nothing.
pub(crate) fn about_a_row(engine: &Engine, id: CommandId) -> String {
    let view = engine.view();
    let command = view.command_place(id).and_then(|at| view.commands.get(at));
    match command.map(|it| (it.role, it.place)) {
        Some((Role::Plain, Place::Page | Place::Tab(_) | Place::Question)) => {
            format!("{:?}", engine.selected())
        }
        Some((Role::Plain, Place::Row(row))) => format!("{row:?}"),
        _ => String::new(),
    }
}
