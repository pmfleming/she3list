//! The fields: what a field holds, and what its keys do while it is edited.

use super::ids::{FieldId, Label, OptionId, StateId, TabId};
use super::plain::{alike, at as entry, times};
use super::ruler::{Stop, clamp};
use super::text::{Selection, Text, copy, same};
use tv_contract::contract;

/// One option of a choice.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone, Copy))]
pub struct Choice {
    /// Its name in the panel's record.
    pub id: OptionId,
    /// What the bar calls it.
    pub name: Label,
    /// It is shown but cannot be chosen.
    pub asleep: bool,
    /// Why not.
    pub why: Option<Label>,
}

/// How a choice is laid out. This decides which arrows it answers to.
#[derive(Clone, Copy)]
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq))]
pub enum Layout {
    /// One line of options.
    Line,
    /// Lines of this many options.
    Grid(u32),
    /// A long list that scrolls inside.
    Reel,
}

/// The two marks of a linked pair.
#[derive(Clone, Copy)]
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq))]
pub enum End {
    /// The lower one.
    Lower,
    /// The upper one.
    Upper,
}

/// The parts of an address with a prefix: four bytes and the prefix length.
/// An empty part is `None`.
pub type Address = [Option<u32>; 5];

/// How the bar writes the value of a field.
#[derive(Clone, Copy)]
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq))]
pub struct Wording {
    /// What stands after the number ("%", " min").
    pub unit: Label,
    /// A word for nothing ("Always"), if there is one.
    pub zero: Option<Label>,
    /// The panel's own way of writing this value, by number. 0 is plain.
    pub format: u32,
}

/// What a field is made of, with its present value.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub enum Control {
    /// On or off.
    Switch {
        /// Is it on?
        on: bool,
    },
    /// One of several.
    Pick {
        /// All of them, in order.
        options: Vec<Choice>,
        /// The chosen one.
        chosen: Option<OptionId>,
        /// How they are laid out.
        layout: Layout,
    },
    /// A number on a line.
    Slider {
        /// The value, always inside the limits.
        value: i64,
        /// Lowest value.
        min: i64,
        /// Highest value.
        max: i64,
        /// One step.
        step: i64,
        /// How many steps Shift takes; 0 means the usual five.
        big: i64,
        /// An uneven ruler; empty for an even one.
        stops: Vec<Stop>,
    },
    /// A number that is typed or stepped.
    Number {
        /// The value; `None` while nothing is typed.
        value: Option<i64>,
        /// Lowest valid value.
        min: i64,
        /// Highest valid value.
        max: i64,
        /// One step.
        step: i64,
    },
    /// Two numbers that keep a distance.
    Pair {
        /// The lower one.
        lower: i64,
        /// The upper one.
        upper: i64,
        /// Lowest value of the lower one.
        min: i64,
        /// Highest value of the upper one.
        max: i64,
        /// The least distance.
        gap: i64,
        /// The mark that the keys move: the one that is edited.
        editing: End,
        /// The ruler.
        stops: Vec<Stop>,
    },
    /// An address with a prefix length.
    Address {
        /// The five parts.
        parts: Address,
        /// The part that is edited, 0 to 4.
        editing: usize,
        /// The marker went on by itself, so one separator is swallowed.
        moved_on: bool,
    },
    /// Words. The text box itself belongs to the caller.
    Words {
        /// The text.
        text: Text,
        /// The chosen part.
        chosen: Selection,
        /// A note of several lines.
        note: bool,
    },
    /// The panel's own picture. The engine keeps its value and never reads it.
    Own {
        /// The value, in the panel's own writing.
        value: Text,
        /// The part of the picture that is edited.
        editing: u32,
        /// ↑ ↓ mean something in it.
        up_down: bool,
        /// ← → mean something in it.
        left_right: bool,
        /// What the bar says for its value.
        said: Option<Label>,
    },
}

/// The value of a field, apart from how the field looks.
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Value {
    /// Of a switch.
    Switch(bool),
    /// Of a choice.
    Pick(Option<OptionId>),
    /// Of a slider.
    Amount(i64),
    /// Of a number.
    Number(Option<i64>),
    /// Of a linked pair.
    Pair(i64, i64),
    /// Of an address.
    Address(Address),
    /// Of a text.
    Words(Text),
    /// Of the panel's own picture.
    Own(Text),
}

/// Are the two addresses the same?
fn same_address(a: &Address, b: &Address) -> bool {
    let mut i = 0;
    while i < 5 {
        if !alike(part_at(a, i), part_at(b, i)) {
            return false;
        }
        i = i.saturating_add(1);
    }
    true
}

// Written out, because the translator has no model for copying and comparing
// an `Option` or a character.
impl Clone for Value {
    fn clone(&self) -> Value {
        match self {
            Value::Switch(on) => Value::Switch(*on),
            Value::Pick(id) => Value::Pick(*id),
            Value::Amount(n) => Value::Amount(*n),
            Value::Number(n) => Value::Number(*n),
            Value::Pair(a, b) => Value::Pair(*a, *b),
            Value::Address(parts) => Value::Address(*parts),
            Value::Words(text) => Value::Words(copy(text)),
            Value::Own(value) => Value::Own(copy(value)),
        }
    }
}

impl PartialEq for Value {
    #[contract(
        id = "kit.value.eq",
        promise = "Two values, or two owners, are equal if everything in them is, and the copy of a value is that value.",
        statement = r#"
            (∀ a b : core.field.Value, ∃ r,
                core.field.Value.Insts.CoreCmpPartialEqValue.eq a b = ok r ∧ (r = true ↔ a = b)) ∧
              (∀ a b : core.memory.Owner, ∃ r,
                core.memory.Owner.Insts.CoreCmpPartialEqOwner.eq a b = ok r ∧ (r = true ↔ a = b)) ∧
              (∀ a : core.field.Value, core.field.Value.Insts.CoreCloneClone.clone a = ok a)
        "#,
        tier = T4,
    )]
    fn eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Switch(a), Value::Switch(b)) => *a == *b,
            (Value::Pick(a), Value::Pick(b)) => alike(*a, *b),
            (Value::Amount(a), Value::Amount(b)) => *a == *b,
            (Value::Number(a), Value::Number(b)) => alike(*a, *b),
            (Value::Pair(a, b), Value::Pair(c, d)) => *a == *c && *b == *d,
            (Value::Address(a), Value::Address(b)) => same_address(a, b),
            (Value::Words(a), Value::Words(b)) => same(a, b),
            (Value::Own(a), Value::Own(b)) => same(a, b),
            _ => false,
        }
    }
}

impl Eq for Value {}

/// A copy of a value that may be missing.
pub fn copied(value: &Option<Value>) -> Option<Value> {
    match value {
        Some(v) => Some(v.clone()),
        None => None,
    }
}

/// The keys a field can answer to.
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug, Clone, Copy))]
pub enum FieldKey {
    /// ←
    Left,
    /// →
    Right,
    /// ↑
    Up,
    /// ↓
    Down,
    /// Home
    Home,
    /// End
    End,
    /// Backspace
    Backspace,
    /// 0 to 9
    Digit(u32),
    /// "."
    Dot,
    /// "/"
    Slash,
}

/// What became of a key inside a field.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone, Copy))]
pub enum Took {
    /// The field used it and holds this value now.
    Changed,
    /// The field used it; only the part that is edited changed.
    Moved,
    /// The field has no use for it.
    Nothing,
}

/// The highest value of part `i` of an address.
pub fn part_limit(i: usize) -> u32 {
    if i < 4 { 255 } else { 32 }
}

/// The first part of an address that is empty or too high.
pub fn invalid_part(parts: &Address) -> Option<usize> {
    let mut i = 0;
    while i < 5 {
        match parts.get(i) {
            Some(Some(n)) if *n <= part_limit(i) => {}
            _ => return Some(i),
        }
        i = i.saturating_add(1);
    }
    None
}

/// Keeps the first `most` digits of a number that is not negative.
fn first_digits(n: i64, highest: i64) -> i64 {
    let mut n = n;
    while n > highest {
        n = n.checked_div(10).unwrap_or(0);
    }
    n
}

/// A digit typed after a number, or in its place. Four characters at most, a
/// minus sign counts as one.
#[contract(
    id = "kit.field.typed",
    promise = "A typed number has four characters at most, the minus sign counted.",
    statement = r#"
        ∀ (old : Option Std.I64) (fresh : Bool) (digit : Std.U32),
          digit.val ≤ 9 → ∃ n, core.field.typed_number old fresh digit = ok n ∧
            -999 ≤ n.val ∧ n.val ≤ 9999
    "#,
    tier = T4,
)]
pub fn typed_number(old: Option<i64>, fresh: bool, digit: u32) -> i64 {
    let digit = digit as i64;
    match old {
        Some(n) if !fresh && n > 0 => first_digits(times(n, 10).saturating_add(digit), 9999),
        Some(n) if !fresh && n < 0 => {
            let size = 0_i64.saturating_sub(n);
            0_i64.saturating_sub(first_digits(times(size, 10).saturating_add(digit), 999))
        }
        _ => digit,
    }
}

/// A number without its last digit.
pub fn shorter_number(old: Option<i64>) -> Option<i64> {
    match old {
        Some(n) if n >= 10 || n <= -10 => n.checked_div(10),
        _ => None,
    }
}

/// The same for one part of an address.
fn typed_part(old: Option<u32>, fresh: bool, digit: u32) -> u32 {
    match old {
        Some(n) if !fresh && n > 0 => {
            let more = times(n as i64, 10).saturating_add(digit as i64);
            first_digits(more, 9999) as u32
        }
        _ => digit,
    }
}

/// Moves one mark of a linked pair to `to`. The other is pushed if it stands
/// nearer than `gap`.
#[contract(
    id = "kit.field.pair",
    promise = "The two marks keep their distance and their limits. The mark in the hand goes where it is asked to, as far as that allows, and the other moves only if it is pushed.",
    statement = r#"
        ∀ (a b «to» min max gap : Std.I64) (m : core.field.End),
          0 ≤ gap.val → min.val ≤ a.val → a.val + gap.val ≤ b.val → b.val ≤ max.val →
          -2^62 < min.val → max.val < 2^62 →
          ∃ a' b', core.field.moved_pair (a, b) m «to» (min, max) gap = ok (a', b') ∧
            min.val ≤ a'.val ∧ a'.val + gap.val ≤ b'.val ∧ b'.val ≤ max.val ∧
            (m = core.field.End.Lower →
              a'.val = Max.max min.val (Min.min («to»).val (max.val - gap.val)) ∧
              (b' = b ∨ (b.val < b'.val ∧ b'.val = a'.val + gap.val))) ∧
            (m = core.field.End.Upper →
              b'.val = Max.max (min.val + gap.val) (Min.min («to»).val max.val) ∧
              (a' = a ∨ (a'.val < a.val ∧ a'.val = b'.val - gap.val)))
    "#,
    tier = T4,
)]
pub fn moved_pair(
    (lower, upper): (i64, i64),
    end: End,
    to: i64,
    (min, max): (i64, i64),
    gap: i64,
) -> (i64, i64) {
    match end {
        End::Lower => {
            let lower = clamp(to, min, max.saturating_sub(gap));
            let least = lower.saturating_add(gap);
            (lower, if upper < least { least } else { upper })
        }
        End::Upper => {
            let upper = clamp(to, min.saturating_add(gap), max);
            let most = upper.saturating_sub(gap);
            (if lower > most { most } else { lower }, upper)
        }
    }
}

/// The options of a choice that can be chosen.
fn awake(options: &[Choice]) -> Vec<OptionId> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < options.len() {
        if let Some(o) = options.get(i) {
            if !o.asleep {
                out.push(o.id);
            }
        }
        i = i.saturating_add(1);
    }
    out
}

/// Where an option stands in a list.
fn index_of(list: &[OptionId], id: OptionId) -> Option<usize> {
    let mut i = 0;
    while i < list.len() {
        if let Some(x) = list.get(i) {
            if *x == id {
                return Some(i);
            }
        }
        i = i.saturating_add(1);
    }
    None
}

/// Is there an option with this name?
fn has_option(options: &[Choice], id: OptionId) -> bool {
    let mut i = 0;
    while i < options.len() {
        if let Some(o) = options.get(i) {
            if o.id == id {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}

/// The option an arrow leads to. A move that leads nowhere stays.
fn next_option(
    options: &[Choice],
    chosen: Option<OptionId>,
    layout: Layout,
    key: FieldKey,
) -> Option<Option<OptionId>> {
    let open = awake(options);
    let columns = match layout {
        Layout::Grid(n) => {
            let n = n as usize;
            if n > 0 && n < open.len() { n } else { 0 }
        }
        _ => 0,
    };
    let (by, forward) = match (key, layout) {
        (FieldKey::Left | FieldKey::Right, Layout::Reel) => return None,
        (FieldKey::Left, _) => (1, false),
        (FieldKey::Right, _) => (1, true),
        (FieldKey::Up, Layout::Reel) => (1, false),
        (FieldKey::Down, Layout::Reel) => (1, true),
        (FieldKey::Up, _) if columns > 0 => (columns, false),
        (FieldKey::Down, _) if columns > 0 => (columns, true),
        _ => return None,
    };
    if open.is_empty() {
        return Some(chosen);
    }
    let at = match chosen {
        Some(id) => index_of(&open, id),
        None => None,
    };
    let Some(at) = at else {
        return Some(entry(&open, 0));
    };
    let to = if forward {
        at.checked_add(by)
    } else {
        at.checked_sub(by)
    };
    let next = match to {
        Some(to) => entry(&open, to),
        None => None,
    };
    Some(match next {
        Some(id) => Some(id),
        None => entry(&open, at),
    })
}

impl Control {
    /// The value it holds.
    pub fn value(&self) -> Value {
        match self {
            Control::Switch { on } => Value::Switch(*on),
            Control::Pick { chosen, .. } => Value::Pick(*chosen),
            Control::Slider { value, .. } => Value::Amount(*value),
            Control::Number { value, .. } => Value::Number(*value),
            Control::Pair { lower, upper, .. } => Value::Pair(*lower, *upper),
            Control::Address { parts, .. } => Value::Address(*parts),
            Control::Words { text, .. } => Value::Words(text.clone()),
            Control::Own { value, .. } => Value::Own(value.clone()),
        }
    }

    /// Gives it a value. A slider keeps it inside its limits; a choice knows
    /// only its own options. A value of another kind changes nothing.
    #[contract(
        id = "kit.field.slider",
        promise = "A slider never leaves its limits.",
        statement = r#"
            ∀ (value min max step big : Std.I64)
              (stops : alloc.vec.Vec core.ruler.Stop) (v : core.field.Value) (k : core.field.FieldKey)
              (shift fresh : Bool), min.val ≤ value.val → value.val ≤ max.val →
              (∃ value', core.field.Control.put (.Slider value min max step big stops) v
                  = ok (.Slider value' min max step big stops) ∧
                min.val ≤ value'.val ∧ value'.val ≤ max.val) ∧
              (∃ took value' fresh', core.field.Control.key (.Slider value min max step big stops) k shift fresh
                  = ok (took, .Slider value' min max step big stops, fresh') ∧
                min.val ≤ value'.val ∧ value'.val ≤ max.val)
        "#,
        tier = T4,
    )]
    #[contract(
        id = "kit.field.choice",
        promise = "A choice holds nothing, or one of its options.",
        statement = r#"
            ∀ (options : alloc.vec.Vec core.field.Choice)
              (chosen : Option core.ids.OptionId) (layout : core.field.Layout) (v : core.field.Value)
              (k : core.field.FieldKey) (shift fresh : Bool),
              (chosen = none ∨ ∃ x ∈ options.val, chosen = some x.id) →
              (∃ chosen', core.field.Control.put (.Pick options chosen layout) v
                  = ok (.Pick options chosen' layout) ∧
                (chosen' = none ∨ ∃ x ∈ options.val, chosen' = some x.id)) ∧
              (∃ took chosen' fresh', core.field.Control.key (.Pick options chosen layout) k shift fresh
                  = ok (took, .Pick options chosen' layout, fresh') ∧
                (chosen' = none ∨ ∃ x ∈ options.val, chosen' = some x.id))
        "#,
        tier = T4,
    )]
    pub fn put(&mut self, new: Value) {
        match (self, new) {
            (Control::Switch { on }, Value::Switch(v)) => *on = v,
            (
                Control::Pick {
                    options, chosen, ..
                },
                Value::Pick(v),
            ) => {
                *chosen = match v {
                    Some(id) if has_option(options, id) => Some(id),
                    _ => None,
                };
            }
            (
                Control::Slider {
                    value, min, max, ..
                },
                Value::Amount(v),
            ) => {
                *value = clamp(v, *min, *max);
            }
            (Control::Number { value, .. }, Value::Number(v)) => *value = v,
            (Control::Pair { lower, upper, .. }, Value::Pair(a, b)) => {
                *lower = a;
                *upper = b;
            }
            (Control::Address { parts, .. }, Value::Address(v)) => *parts = v,
            (Control::Words { text, chosen, .. }, Value::Words(v)) => {
                // The caret stays if the text does not change.
                if !same(text, &v) {
                    *chosen = Selection::at(v.len());
                    *text = v;
                }
            }
            (Control::Own { value, .. }, Value::Own(v)) => *value = v,
            _ => {}
        }
    }

    /// Is the value one that must not be saved? Only numbers and addresses
    /// know this by themselves; for others the panel says so.
    pub fn is_invalid(&self) -> bool {
        match self {
            Control::Number {
                value, min, max, ..
            } => match value {
                Some(n) => *n < *min || *n > *max,
                None => true,
            },
            Control::Address { parts, .. } => invalid_part(parts).is_some(),
            _ => false,
        }
    }

    /// Does the control judge its value by itself?
    pub fn judges(&self) -> bool {
        matches!(self, Control::Number { .. } | Control::Address { .. })
    }

    /// Is it a switch?
    pub fn is_switch(&self) -> bool {
        matches!(self, Control::Switch { .. })
    }

    /// Is it a text box?
    pub fn is_words(&self) -> bool {
        matches!(self, Control::Words { .. })
    }

    /// Is it the panel's own picture?
    pub fn is_own(&self) -> bool {
        matches!(self, Control::Own { .. })
    }

    /// The chosen part of a text.
    pub fn selection(&self) -> Option<Selection> {
        match self {
            Control::Words { chosen, .. } => Some(*chosen),
            _ => None,
        }
    }

    /// Is it a note of several lines?
    pub fn is_note(&self) -> bool {
        matches!(self, Control::Words { note: true, .. })
    }

    /// The part that is edited, as a plain number.
    pub fn editing(&self) -> u32 {
        match self {
            Control::Pair { editing, .. } => match editing {
                End::Lower => 0,
                End::Upper => 1,
            },
            Control::Address { editing, .. } => {
                if *editing < 4 {
                    *editing as u32
                } else {
                    4
                }
            }
            Control::Own { editing, .. } => *editing,
            _ => 0,
        }
    }

    /// Goes on with this part.
    pub fn edit_part(&mut self, part: u32) {
        match self {
            Control::Pair { editing, .. } => {
                *editing = if part == 0 { End::Lower } else { End::Upper };
            }
            Control::Address {
                editing, moved_on, ..
            } => {
                *editing = if part < 4 { part as usize } else { 4 };
                *moved_on = false;
            }
            Control::Own { editing, .. } => *editing = part,
            _ => {}
        }
    }

    /// Goes on with the part of an address that is invalid.
    pub fn edit_invalid_part(&mut self) {
        if let Control::Address { parts, editing, .. } = self {
            if let Some(part) = invalid_part(parts) {
                *editing = part;
            }
        }
    }

    /// A key while the field is edited. `fresh` is true until something is
    /// typed: then the first digit takes the place of the old value.
    #[contract(
        id = "kit.field.address",
        promise = "The held part is always one of the five, and a key changes no other part.",
        statement = r#"
            ∀ (parts : Array (Option Std.U32) 5#usize)
              (held : Std.Usize) (moved_on : Bool) (k : core.field.FieldKey) (shift fresh : Bool),
              held.val ≤ 4 → ∃ took parts' held' moved_on' fresh',
                core.field.Control.key (.Address parts held moved_on) k shift fresh
                  = ok (took, .Address parts' held' moved_on', fresh') ∧
                held'.val ≤ 4 ∧ ∀ j : Nat, j ≠ held.val → parts'.val[j]? = parts.val[j]?
        "#,
        tier = T4,
    )]
    pub fn key(&mut self, key: FieldKey, shift: bool, fresh: &mut bool) -> Took {
        match self {
            Control::Switch { .. } | Control::Words { .. } | Control::Own { .. } => Took::Nothing,
            Control::Pick {
                options,
                chosen,
                layout,
            } => match next_option(options, *chosen, *layout, key) {
                Some(next) => {
                    *chosen = next;
                    Took::Changed
                }
                None => Took::Nothing,
            },
            Control::Slider {
                value,
                min,
                max,
                step,
                big,
                ..
            } => {
                let many = if !shift {
                    1
                } else if *big == 0 {
                    5
                } else {
                    *big
                };
                let by = times(*step, many);
                let to = match key {
                    FieldKey::Home => *min,
                    FieldKey::End => *max,
                    FieldKey::Right | FieldKey::Up => value.saturating_add(by),
                    FieldKey::Left | FieldKey::Down => value.saturating_sub(by),
                    _ => return Took::Nothing,
                };
                *value = clamp(to, *min, *max);
                Took::Changed
            }
            Control::Number {
                value,
                min,
                max,
                step,
            } => {
                let by = if shift { times(*step, 5) } else { *step };
                let now = value.unwrap_or(0);
                *value = match key {
                    FieldKey::Right | FieldKey::Up => {
                        Some(clamp(now.saturating_add(by), *min, *max))
                    }
                    FieldKey::Left | FieldKey::Down => {
                        Some(clamp(now.saturating_sub(by), *min, *max))
                    }
                    FieldKey::Home => Some(*min),
                    FieldKey::End => Some(*max),
                    FieldKey::Digit(d) => {
                        let was = *fresh;
                        *fresh = false;
                        Some(typed_number(*value, was, d))
                    }
                    FieldKey::Backspace => {
                        *fresh = false;
                        shorter_number(*value)
                    }
                    _ => return Took::Nothing,
                };
                Took::Changed
            }
            Control::Pair {
                lower,
                upper,
                min,
                max,
                gap,
                editing,
                ..
            } => {
                let by = if shift { 5 } else { 1 };
                let now = match editing {
                    End::Lower => *lower,
                    End::Upper => *upper,
                };
                let to = match key {
                    FieldKey::Up => {
                        *editing = End::Upper;
                        return Took::Moved;
                    }
                    FieldKey::Down => {
                        *editing = End::Lower;
                        return Took::Moved;
                    }
                    FieldKey::Right => now.saturating_add(by),
                    FieldKey::Left => now.saturating_sub(by),
                    _ => return Took::Nothing,
                };
                let (a, b) = moved_pair((*lower, *upper), *editing, to, (*min, *max), *gap);
                *lower = a;
                *upper = b;
                Took::Changed
            }
            Control::Address {
                parts,
                editing,
                moved_on,
            } => address_key(parts, editing, moved_on, key, shift, fresh),
        }
    }
}

/// One part of an address.
fn part_at(parts: &Address, at: usize) -> Option<u32> {
    match parts.get(at) {
        Some(p) => *p,
        None => None,
    }
}

/// The keys of an address.
fn address_key(
    parts: &mut Address,
    editing: &mut usize,
    moved_on: &mut bool,
    key: FieldKey,
    shift: bool,
    fresh: &mut bool,
) -> Took {
    let was_moved = *moved_on;
    *moved_on = false;
    let at = if *editing > 4 { 4 } else { *editing };
    let old = part_at(parts, at);
    let limit = part_limit(at) as i64;
    let new = match key {
        FieldKey::Dot | FieldKey::Slash => {
            if !was_moved {
                *editing = if key == FieldKey::Slash || at >= 4 {
                    4
                } else {
                    at.saturating_add(1)
                };
                *fresh = true;
            }
            return Took::Moved;
        }
        FieldKey::Left => {
            *editing = at.saturating_sub(1);
            *fresh = true;
            return Took::Moved;
        }
        FieldKey::Right => {
            *editing = if at >= 4 { 4 } else { at.saturating_add(1) };
            *fresh = true;
            return Took::Moved;
        }
        FieldKey::Up | FieldKey::Down => {
            let by = if shift { 10 } else { 1 };
            let now = old.unwrap_or(0) as i64;
            let to = if key == FieldKey::Up {
                now.saturating_add(by)
            } else {
                now.saturating_sub(by)
            };
            Some(clamp(to, 0, limit) as u32)
        }
        FieldKey::Digit(d) => {
            let was = *fresh;
            *fresh = false;
            Some(typed_part(old, was, d))
        }
        FieldKey::Backspace => {
            *fresh = false;
            match old {
                None if at > 0 => {
                    *editing = at.saturating_sub(1);
                    return Took::Moved;
                }
                Some(n) if n >= 10 => n.checked_div(10),
                _ => None,
            }
        }
        FieldKey::Home | FieldKey::End => return Took::Nothing,
    };
    if let Some(p) = parts.get_mut(at) {
        *p = new;
    }
    if let (FieldKey::Digit(_), Some(n)) = (key, new) {
        if at < 4 && n >= 100 {
            *editing = at.saturating_add(1);
            *fresh = true;
            *moved_on = true;
        }
    }
    Took::Changed
}

/// Where a field stands.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Zone {
    /// On the page, on every tab.
    Page,
    /// On the page, on this tab only.
    Tab(TabId),
    /// In the question that lies over the panel.
    Question,
}

/// What is wrong after a save that failed.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct Failed {
    /// What the bar says; `None` for "Name not saved".
    pub says: Option<Label>,
    /// What had been asked for.
    pub wanted: Option<Value>,
    /// What somebody else put there meanwhile.
    pub theirs: Option<Value>,
}

/// One editable setting, as it is drawn.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct Field {
    /// Its name in the panel's record.
    pub id: FieldId,
    /// What the bar calls it.
    pub name: Label,
    /// Where it stands.
    pub zone: Zone,
    /// What it is made of.
    pub control: Control,
    /// How the bar words its value.
    pub wording: Wording,
    /// What the bar says while the marker is on it.
    pub help: Option<Label>,
    /// What a valid value is.
    pub rule: Option<Label>,
    /// It cannot be used now.
    pub off: bool,
    /// Why not.
    pub why: Option<Label>,
    /// Its service is busy: a changed value has to wait, for this reason.
    pub wait: Option<Label>,
    /// Saving it does something; it holds no setting.
    pub acts: bool,
    /// Tab keeps what is in the hand, as Enter does. A field that `acts` says so if
    /// its value is set there; without it Tab gives the old value back, so that going
    /// past a field never does what it does. Every other field is kept by Tab anyway.
    pub tab_keeps: bool,
    /// It only changes the view: remembered, never reported as saved.
    pub view_only: bool,
    /// Its value is never said aloud.
    pub secret: bool,
    /// A question begins here.
    pub first: bool,
    /// In a question its help says more than its value.
    pub tells: bool,
    /// It can only be looked at; the bar shows its arrows.
    pub looks: bool,
    /// The panel says its value is invalid.
    pub invalid: bool,
    /// Several things with different values.
    pub mixed: bool,
    /// On its way to the service.
    pub saving: bool,
    /// Queued behind another save.
    pub waits: bool,
    /// The last save failed.
    pub failed: Option<Failed>,
    /// The last good value, while a refused one is shown.
    pub good: Option<Value>,
    /// The next digit takes the place of the old value.
    pub fresh: bool,
    /// The state that opens once it is saved.
    pub leads_to: Option<StateId>,
    /// What Enter does while it is edited; `None` for "save".
    pub does: Option<Label>,
}

impl Field {
    /// The last value that was not refused.
    pub fn last_good(&self) -> Value {
        match &self.good {
            Some(good) => good.clone(),
            None => self.control.value(),
        }
    }

    /// The panel's own word for its failed save.
    pub fn failure(&self) -> Option<Label> {
        match &self.failed {
            Some(failed) => failed.says,
            None => None,
        }
    }

    /// Must its value not be saved?
    pub fn is_invalid(&self) -> bool {
        if self.control.judges() {
            self.control.is_invalid()
        } else {
            self.invalid
        }
    }
}
