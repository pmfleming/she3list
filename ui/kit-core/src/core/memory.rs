//! What a panel remembers between its drawings.

use super::field::Value;
use super::ids::{CommandId, FieldId, KindId, Label, RowId, StateId, TabId};
use super::plain::alike;
use super::say::Say;
use super::text::{Selection, Text};
use super::view::Service;
use tv_contract::contract;

/// What a value belongs to.
#[derive(Clone, Copy)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Owner {
    /// The panel's settings.
    Settings,
    /// The question of this state.
    Question(StateId),
    /// This row, or none.
    Row(Option<RowId>),
    /// Something the panel has named by number.
    Thing(u32),
}

impl PartialEq for Owner {
    fn eq(&self, other: &Owner) -> bool {
        match (*self, *other) {
            (Owner::Settings, Owner::Settings) => true,
            (Owner::Question(a), Owner::Question(b)) => a == b,
            (Owner::Row(a), Owner::Row(b)) => alike(a, b),
            (Owner::Thing(a), Owner::Thing(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for Owner {}

/// A saved value.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct Kept {
    /// Whose.
    pub owner: Owner,
    /// Which field.
    pub field: FieldId,
    /// The value.
    pub value: Value,
}

/// A command that holds, and how it stands.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone, Copy))]
pub struct Pressed {
    /// Whose.
    pub owner: Owner,
    /// Which command.
    pub command: CommandId,
    /// Is it pressed?
    pub on: bool,
}

/// The tab that was last open.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone, Copy))]
pub struct LastTab {
    /// Whose.
    pub owner: Owner,
    /// Which.
    pub tab: TabId,
}

/// A save that is on its way.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct OnItsWay {
    /// Whose.
    pub owner: Owner,
    /// Which field.
    pub field: FieldId,
    /// Its name.
    pub name: Label,
    /// What is said when it is done.
    pub says: Say,
    /// When it is done.
    pub until: u64,
    /// Until then it is queued behind another.
    pub queued_until: u64,
    /// Its turn has come.
    pub begun: bool,
    /// Counts the saves, so that two that are done together keep their order.
    pub number: u64,
}

impl OnItsWay {
    /// Stands for an entry that was taken away.
    pub(super) fn none() -> OnItsWay {
        OnItsWay {
            owner: Owner::Settings,
            field: FieldId(0),
            name: Label(0),
            says: Say::Copied,
            until: 0,
            queued_until: 0,
            begun: true,
            number: 0,
        }
    }
}

/// An open edit that is carried over a question or a redraw.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct Carried {
    /// Whose.
    pub owner: Owner,
    /// Which field.
    pub field: FieldId,
    /// Its name.
    pub name: Label,
    /// The draft.
    pub draft: Value,
    /// The value it had before.
    pub before: Value,
    /// The last good value, if a refused one stood there.
    pub good: Option<Value>,
    /// The part that is edited.
    pub editing: u32,
    /// The next digit takes the place of the old value.
    pub fresh: bool,
    /// Several things with different values, not touched.
    pub mixed: bool,
    /// Something was typed, see `Edit::typed`.
    pub typed: bool,
    /// The chosen part of a text.
    pub chosen: Option<Selection>,
}

/// Where the marker was.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone, Copy))]
pub enum WasAt {
    /// In the search.
    Search,
    /// In the list.
    List,
    /// On this field, or on none.
    Field(Option<FieldId>),
}

/// What a question gives back when it closes.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct Behind {
    /// Where the marker was.
    pub at: WasAt,
    /// What the page was about.
    pub owner: Owner,
    /// The open edit.
    pub open: Option<Carried>,
    /// The chosen part of the search.
    pub caret: Option<Selection>,
}

/// What the settings give back when they close.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct BehindSettings {
    /// The state they were opened from.
    pub from: Option<StateId>,
    /// Where the marker was.
    pub at: Option<WasAt>,
    /// The open edit.
    pub open: Option<Carried>,
    /// The chosen part of the search.
    pub caret: Option<Selection>,
}

/// What the log of a stand-alone panel gives back when it closes.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct BehindLog {
    /// The open edit.
    pub open: Option<Carried>,
    /// The field the marker was on.
    pub field: Option<FieldId>,
}

/// The memory of a panel.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct Memory {
    /// Saved values.
    pub values: Vec<Kept>,
    /// Commands that hold.
    pub pressed: Vec<Pressed>,
    /// Open tabs.
    pub tabs: Vec<LastTab>,
    /// Is the page folded away? `None` until the first drawing.
    pub shut: Option<bool>,
    /// The search.
    pub query: Text,
    /// The search in lower case.
    pub folded: Text,
    /// What the list shows.
    pub only: Option<KindId>,
    /// Saves on their way, oldest first.
    pub busy: Vec<OnItsWay>,
    /// When the service is free for the next setting.
    pub free_at: u64,
    /// Counts the saves.
    pub saves: u64,
    /// The selected row, when it was last left.
    pub row: Option<RowId>,
    /// The search is laid to rest.
    pub rest: bool,
    /// The row that stays in a search.
    pub stays: Option<RowId>,
    /// What the service has to say.
    pub service: Option<Service>,
    /// What lies behind the settings.
    pub settings: BehindSettings,
    /// What lies behind the log.
    pub log: Option<BehindLog>,
}

impl Memory {
    /// Nothing remembered.
    pub fn new() -> Memory {
        Memory {
            values: Vec::new(),
            pressed: Vec::new(),
            tabs: Vec::new(),
            shut: None,
            query: Vec::new(),
            folded: Vec::new(),
            only: None,
            busy: Vec::new(),
            free_at: 0,
            saves: 0,
            row: None,
            rest: false,
            stays: None,
            service: None,
            settings: BehindSettings {
                from: None,
                at: None,
                open: None,
                caret: None,
            },
            log: None,
        }
    }

    /// The saved value of a field.
    pub fn value(&self, owner: Owner, field: FieldId) -> Option<Value> {
        let mut i = 0;
        while i < self.values.len() {
            if let Some(k) = self.values.get(i) {
                if k.owner == owner && k.field == field {
                    return Some(k.value.clone());
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Remembers a value.
    #[contract(
        id = "kit.draft.owner",
        promise = "A value kept for one thing is never found under another thing or another field.",
        statement = r#"
            ∀ (m m' : core.memory.Memory) (o : core.memory.Owner) (f : core.ids.FieldId)
              (v : core.field.Value), core.memory.Memory.keep m o f v = ok m' →
              core.memory.Memory.value m' o f = ok (some v) ∧
              ∀ o' f', (o', f') ≠ (o, f) →
                core.memory.Memory.value m' o' f' = core.memory.Memory.value m o' f'
        "#,
        tier = T4,
    )]
    pub fn keep(&mut self, owner: Owner, field: FieldId, value: Value) {
        let mut i = 0;
        while i < self.values.len() {
            if let Some(k) = self.values.get_mut(i) {
                if k.owner == owner && k.field == field {
                    k.value = value;
                    return;
                }
            }
            i = i.saturating_add(1);
        }
        self.values.push(Kept {
            owner,
            field,
            value,
        });
    }

    /// How a holding command stands.
    pub fn is_pressed(&self, owner: Owner, command: CommandId) -> Option<bool> {
        let mut i = 0;
        while i < self.pressed.len() {
            if let Some(p) = self.pressed.get(i) {
                if p.owner == owner && p.command == command {
                    return Some(p.on);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Remembers how a holding command stands.
    pub fn press(&mut self, owner: Owner, command: CommandId, on: bool) {
        let mut i = 0;
        while i < self.pressed.len() {
            if let Some(p) = self.pressed.get_mut(i) {
                if p.owner == owner && p.command == command {
                    p.on = on;
                    return;
                }
            }
            i = i.saturating_add(1);
        }
        self.pressed.push(Pressed { owner, command, on });
    }

    /// The tab that was last open.
    pub fn tab(&self, owner: Owner) -> Option<TabId> {
        let mut i = 0;
        while i < self.tabs.len() {
            if let Some(t) = self.tabs.get(i) {
                if t.owner == owner {
                    return Some(t.tab);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Remembers the open tab.
    pub fn keep_tab(&mut self, owner: Owner, tab: TabId) {
        let mut i = 0;
        while i < self.tabs.len() {
            if let Some(t) = self.tabs.get_mut(i) {
                if t.owner == owner {
                    t.tab = tab;
                    return;
                }
            }
            i = i.saturating_add(1);
        }
        self.tabs.push(LastTab { owner, tab });
    }

    /// Where a save of this field stands in the queue.
    pub fn busy_place(&self, owner: Owner, field: FieldId) -> Option<usize> {
        let mut i = 0;
        while i < self.busy.len() {
            if let Some(b) = self.busy.get(i) {
                if b.owner == owner && b.field == field {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Is anything looked for or filtered?
    pub fn searching(&self) -> bool {
        !self.query.is_empty() || self.only.is_some()
    }
}

impl Default for Memory {
    fn default() -> Self {
        Memory::new()
    }
}
