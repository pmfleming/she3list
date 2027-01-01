//! What a panel tells the engine of its fields and commands, in few words. Everything
//! begins with nothing special about it; [`Told`] and [`Does`] add what is.

use kit_core::core::field::{Choice, Control, Field, Layout, Mark, Wording, Zone};
use kit_core::core::ids::{CommandId, FieldId, Label, OptionId, TabId};
use kit_core::core::ruler::Stop;
use kit_core::core::text::Selection;
use kit_core::core::view::{Chord, Command, Goto, Holding, Place, Role, Tab};
use kit_core::desk::words::letters;

use crate::words::Words;

/// A letter with Alt.
pub fn alt(letter: char) -> Chord {
    Chord::Alt(letter as u32)
}

/// A field.
pub fn field(words: &mut Words, id: FieldId, name: &str, zone: Zone, c: Control) -> Field {
    Field {
        id,
        name: words.label(name),
        zone,
        control: c,
        wording: Wording {
            unit: Label(0),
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

/// Adds what a field says beside its value.
pub trait Told: Sized {
    /// What the status line says while it is marked.
    fn help(self, words: &mut Words, help: &str) -> Self;
    /// What it takes, said while its value is wrong.
    fn rule(self, words: &mut Words, rule: &str) -> Self;
    /// What stands behind its value.
    fn unit(self, words: &mut Words, unit: &str) -> Self;
    /// It does not apply, if there is a reason.
    fn off(self, why: Option<Label>) -> Self;
}

impl Told for Field {
    fn help(mut self, words: &mut Words, help: &str) -> Self {
        self.help = Some(words.label(help));
        self
    }
    fn rule(mut self, words: &mut Words, rule: &str) -> Self {
        self.rule = Some(words.label(rule));
        self
    }
    fn unit(mut self, words: &mut Words, unit: &str) -> Self {
        self.wording.unit = words.label(unit);
        self
    }
    fn off(mut self, why: Option<Label>) -> Self {
        self.off = why.is_some();
        self.why = why;
        self
    }
}

/// A switch.
pub fn switch(on: bool) -> Control {
    Control::Switch { on }
}

/// One of several. They are numbered from 0.
pub fn pick(words: &mut Words, names: &[&str], chosen: u32, layout: Layout) -> Control {
    let options = (names.iter().enumerate()).map(|(at, name)| Choice {
        id: OptionId(at as u32),
        name: words.label(name),
        asleep: false,
        why: None,
    });
    Control::Pick {
        options: options.collect(),
        chosen: Some(OptionId(chosen)),
        layout,
    }
}

/// A value on a line.
pub fn slider(value: i64, min: i64, max: i64, step: i64) -> Control {
    Control::Slider {
        value,
        min,
        max,
        step,
        big: 0,
        stops: Vec::new(),
    }
}

/// A number.
pub fn number(value: i64, min: i64, max: i64, step: i64) -> Control {
    Control::Number {
        value: Some(value),
        min,
        max,
        step,
    }
}

/// A linked pair: its two values, its limits, its least distance and its ruler.
pub fn pair(at: (i64, i64), limits: (i64, i64), gap: i64, ruler: &[(i64, i32)]) -> Control {
    let stop = |(value, percent): &(i64, i32)| Stop {
        value: *value,
        percent: *percent,
    };
    Control::Pair {
        lower: at.0,
        upper: at.1,
        min: limits.0,
        max: limits.1,
        gap,
        held: Mark::Upper,
        stops: ruler.iter().map(stop).collect(),
    }
}

/// A text; a `note` has several lines.
pub fn text(text: &str, note: bool) -> Control {
    let text = letters(text);
    Control::Words {
        chosen: Selection::at(text.len()),
        text,
        note,
    }
}

/// A command.
pub fn command(words: &mut Words, id: CommandId, key: Chord, at: Place, n: &str) -> Command {
    let name = words.label(n);
    named(id, key, at, name)
}

/// A command whose name has a label already.
pub fn named(id: CommandId, key: Chord, place: Place, name: Label) -> Command {
    Command {
        id,
        key,
        name,
        place,
        role: Role::Plain,
        asleep: false,
        why: None,
        done: None,
        done_off: None,
        goto: None,
        holding: None,
        primary: false,
        direct: false,
        on_esc: false,
        on_space: false,
    }
}

/// Adds what a command does.
pub trait Does: Sized {
    /// It is one the engine knows.
    fn role(self, role: Role) -> Self;
    /// Enter runs it.
    fn main(self) -> Self;
    /// It leads somewhere.
    fn to(self, goto: Goto) -> Self;
    /// What is said when it is done.
    fn done(self, says: Label) -> Self;
    /// It stays pressed until it is pressed again.
    fn holds(self, name_on: Label, done_off: Label) -> Self;
    /// It cannot be used, if there is a reason.
    fn asleep(self, why: Option<Label>) -> Self;
    /// Escape runs it too.
    fn on_esc(self) -> Self;
    /// The space bar runs it too.
    fn on_space(self) -> Self;
}

impl Does for Command {
    fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }
    fn main(mut self) -> Self {
        self.primary = true;
        self
    }
    fn to(mut self, goto: Goto) -> Self {
        self.goto = Some(goto);
        self
    }
    fn done(mut self, says: Label) -> Self {
        self.done = Some(says);
        self
    }
    fn holds(mut self, name_on: Label, done_off: Label) -> Self {
        self.holding = Some(Holding {
            on: false,
            name_on: Some(name_on),
        });
        self.done_off = Some(done_off);
        self
    }
    fn asleep(mut self, why: Option<Label>) -> Self {
        self.asleep = why.is_some();
        self.why = why;
        self
    }
    fn on_esc(mut self) -> Self {
        self.on_esc = true;
        self
    }
    fn on_space(mut self) -> Self {
        self.on_space = true;
        self
    }
}

/// A tab. It sleeps if `why` says so.
pub fn tab(words: &mut Words, id: TabId, key: Chord, name: &str, why: Option<Label>) -> Tab {
    Tab {
        id,
        name: words.label(name),
        key,
        asleep: why,
        marked: false,
        leads_to: None,
    }
}
