//! What a panel hands to the engine: its fixed facts, and one drawing of a
//! state at a time.

use super::field::{Field, Zone};
use super::find::Row;
use super::ids::{CommandId, FieldId, Label, RowId, StateId, TabId};
use super::say::Tone;
use super::text::Text;

/// The key a command wears.
#[derive(Clone, Copy)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Chord {
    /// Alt and this character, lower case.
    Alt(char),
    /// Ctrl and this character, lower case.
    Ctrl(char),
    /// F1 to F12.
    F(u8),
    /// Del.
    Del,
    /// Enter: the act of a question.
    Enter,
    /// Esc: the way out of a question or of a search.
    Esc,
    /// Alt and Enter: the panel's settings.
    AltEnter,
    /// None; it is reached by hand or as the primary.
    None,
}

// Written out: the translator has a model for comparing two characters, but
// not for the comparison that `derive` makes.
impl PartialEq for Chord {
    fn eq(&self, other: &Chord) -> bool {
        match (*self, *other) {
            (Chord::Alt(a), Chord::Alt(b)) | (Chord::Ctrl(a), Chord::Ctrl(b)) => a == b,
            (Chord::F(a), Chord::F(b)) => a == b,
            (Chord::Del, Chord::Del)
            | (Chord::Enter, Chord::Enter)
            | (Chord::Esc, Chord::Esc)
            | (Chord::AltEnter, Chord::AltEnter)
            | (Chord::None, Chord::None) => true,
            _ => false,
        }
    }
}

impl Eq for Chord {}

/// Where a command leads.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Goto {
    /// To this state.
    State(StateId),
    /// To where the panel was before.
    Back,
}

/// Where a command stands. This decides when it can be seen.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Place {
    /// On the line above the list.
    Top,
    /// At the end of this row; seen while the row is selected.
    Row(RowId),
    /// On the page, on every tab.
    Page,
    /// On this tab of the page.
    Tab(TabId),
    /// In the question.
    Question,
    /// In the status bar, put there by the panel.
    Bar,
}

/// What the engine itself does when a command is run.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Role {
    /// Nothing special.
    Plain,
    /// Look again: stands in the search and follows the bar's F5.
    Look,
    /// Opens and closes the panel's settings.
    Settings,
    /// Empties the search and the filter.
    ClearSearch,
    /// Shows or hides the secret of this field.
    Reveal(FieldId),
    /// Copies something; the bar says so.
    Copy,
}

/// A command that stays pressed.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Holding {
    /// Is it pressed?
    pub on: bool,
    /// Its name while it is pressed.
    pub name_on: Option<Label>,
}

/// One button.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Command {
    /// Its name in the panel's record.
    pub id: CommandId,
    /// The key it wears.
    pub key: Chord,
    /// What the bar calls it.
    pub name: Label,
    /// Where it stands.
    pub place: Place,
    /// What the engine does with it.
    pub role: Role,
    /// It cannot be used now.
    pub asleep: bool,
    /// Why not.
    pub why: Option<Label>,
    /// What the bar says afterwards.
    pub done: Option<Label>,
    /// What the bar says after it was let go, if it holds.
    pub done_off: Option<Label>,
    /// The state it leads to.
    pub goto: Option<Goto>,
    /// It stays pressed.
    pub holding: Option<Holding>,
    /// It is what Enter does.
    pub primary: bool,
    /// Acts at once from the narrow list.
    pub direct: bool,
    /// Esc in the list or in an empty search runs it.
    pub on_esc: bool,
    /// Space in the list runs it.
    pub on_space: bool,
}

/// One tab of the page.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Tab {
    /// Its name in the panel's record.
    pub id: TabId,
    /// What the bar calls it.
    pub name: Label,
    /// The key it wears.
    pub key: Chord,
    /// This thing has no such page, for this reason.
    pub asleep: Option<Label>,
    /// The panel marks it by itself, so the engine does not.
    pub marked: bool,
    /// It is a state of its own.
    pub leads_to: Option<StateId>,
}

/// A question over the panel.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Question {
    /// Its one sentence.
    pub says: Label,
    /// Where Esc goes.
    pub esc: Goto,
    /// Why Enter does nothing yet.
    pub firm: Option<Label>,
}

/// A countdown.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Countdown {
    /// Seconds from now.
    pub seconds: u32,
    /// The bar itself tells it.
    pub in_bar: bool,
}

/// F5 as the bar has it.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Look {
    /// It cannot be used now.
    pub asleep: bool,
    /// Why not.
    pub why: Option<Label>,
    /// The state it leads to; `None` if the panel answers by itself.
    pub goto: Option<Goto>,
}

/// The status bar as the panel draws it.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Bar {
    /// The sentence when there is nothing else to say.
    pub says: Label,
    /// That sentence gives way to a service message.
    pub at_rest: bool,
    /// Its colour.
    pub tone: Tone,
    /// Something failed or is unknown: the sentence goes before the help of
    /// a field.
    pub holds: bool,
    /// Something is running: it is not covered by saved messages.
    pub runs: bool,
    /// The sentence is a countdown of its own.
    pub told: bool,
    /// F5.
    pub look: Look,
    /// The panel has put its own keys at the right end.
    pub own_keys: bool,
}

/// The shape of a drawing.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Shape {
    /// List and page.
    Open,
    /// List and page, drawn with the page folded away.
    Narrow,
    /// A stand-alone panel as wide as a list.
    Alone,
    /// A stand-alone panel as wide as list and page.
    Wide,
}

/// The search box as it is drawn.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct SearchBox {
    /// It cannot be used now.
    pub asleep: bool,
    /// The text it is drawn with.
    pub text: Text,
}

/// Where the panel is at home, which may change with its record.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Homes {
    /// Where the settings lead back to; `None` for where they were opened.
    pub after_settings: Option<StateId>,
    /// Where "nothing found" leads back to.
    pub after_nothing: Option<StateId>,
}

/// One drawing of a state.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct View {
    /// Its shape.
    pub shape: Shape,
    /// It has a page at the right.
    pub has_page: bool,
    /// The search box, if there is one.
    pub search: Option<SearchBox>,
    /// The rows, in order.
    pub rows: Vec<Row>,
    /// The row the panel has selected.
    pub selected: Option<RowId>,
    /// No row is selected in this drawing.
    pub no_selection: bool,
    /// The fields, in the order they stand.
    pub fields: Vec<Field>,
    /// The commands, in the order they stand.
    pub commands: Vec<Command>,
    /// The tabs.
    pub tabs: Vec<Tab>,
    /// The tab that is open.
    pub open_tab: Option<TabId>,
    /// The question over it.
    pub question: Option<Question>,
    /// A countdown.
    pub countdown: Option<Countdown>,
    /// The status bar.
    pub bar: Bar,
    /// What the values on the page belong to, if that is not the row.
    pub context: Option<u32>,
    /// Where the panel is at home.
    pub homes: Homes,
    /// The panel wants this field open for editing at once.
    pub start_on: Option<FieldId>,
}

/// What the daemon behind the panel has to say.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Service {
    /// The sentence.
    pub says: Label,
    /// Its colour: busy, warn or err.
    pub tone: Tone,
    /// Where F5 leads meanwhile.
    pub goto: Option<Goto>,
}

/// What is fixed about a state.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct StateFacts {
    /// Which state.
    pub id: StateId,
    /// It is the panel's settings page.
    pub settings: bool,
    /// It carries a service message.
    pub service: bool,
    /// The message is laid over whatever is open; nothing is drawn anew.
    pub laid_over: Option<Service>,
    /// Off or stopped: nothing else is going on.
    pub alone: bool,
    /// It stays when a search finds nothing.
    pub stay: bool,
    /// It lays the search to rest.
    pub any: bool,
    /// It begins in the search.
    pub in_search: bool,
}

/// What is fixed about a panel.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Panel {
    /// Its states. The first one is home.
    pub states: Vec<StateFacts>,
    /// The state for "nothing found".
    pub nothing: Option<StateId>,
    /// The state F5 leads to.
    pub refresh: Option<StateId>,
    /// The state that shows the messages of a stand-alone panel.
    pub log: Option<StateId>,
    /// The tab of the settings that shows the messages.
    pub log_tab: Option<TabId>,
    /// The field of the settings that chooses what the list shows. Its option
    /// 0 shows everything; the others stand for the kind of the same number.
    pub only: Option<FieldId>,
    /// Best match first, and always selected.
    pub ranked: bool,
    /// The service takes one setting after another.
    pub single: bool,
    /// The row acted on stays in a search.
    pub stays: bool,
    /// The panel's own settings hide rows.
    pub hides: bool,
    /// The letter that tries a failed save again.
    pub retry: char,
}

impl Panel {
    /// The facts of a state.
    pub fn facts(&self, id: StateId) -> Option<StateFacts> {
        let mut i = 0;
        while i < self.states.len() {
            if let Some(s) = self.states.get(i) {
                if s.id == id {
                    return Some(*s);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// The state of the panel's settings.
    pub fn settings(&self) -> Option<StateId> {
        let mut i = 0;
        while i < self.states.len() {
            if let Some(s) = self.states.get(i) {
                if s.settings {
                    return Some(s.id);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// The first state.
    pub fn home(&self) -> Option<StateId> {
        match self.states.get(0) {
            Some(s) => Some(s.id),
            None => None,
        }
    }
}

impl View {
    /// The place of a field, by name. A question's field is found only while
    /// `in_question` is asked for.
    pub fn field_place(&self, id: FieldId, in_question: bool) -> Option<usize> {
        let mut i = 0;
        while i < self.fields.len() {
            if let Some(f) = self.fields.get(i) {
                if f.id == id && (f.zone == Zone::Question) == in_question {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// The place of a field, on the page first, then in the question.
    pub fn any_field(&self, id: FieldId) -> Option<usize> {
        match self.field_place(id, false) {
            Some(i) => Some(i),
            None => self.field_place(id, true),
        }
    }

    /// The place of a command.
    pub fn command_place(&self, id: CommandId) -> Option<usize> {
        let mut i = 0;
        while i < self.commands.len() {
            if let Some(c) = self.commands.get(i) {
                if c.id == id {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// The place of a tab.
    pub fn tab_place(&self, id: TabId) -> Option<usize> {
        let mut i = 0;
        while i < self.tabs.len() {
            if let Some(t) = self.tabs.get(i) {
                if t.id == id {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// The place of a row.
    pub fn row_place(&self, id: RowId) -> Option<usize> {
        let mut i = 0;
        while i < self.rows.len() {
            if let Some(r) = self.rows.get(i) {
                if r.id == id {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }
}
