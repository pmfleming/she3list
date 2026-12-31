//! Where the marker may go.

use super::{Behind, CommandId, Engine, FieldId, FieldKey, Focus, Owner, Selection, WasAt};
use crate::core::field::Zone;
use crate::core::ids::TabId;
use crate::core::plain::{at, digit, is};
use crate::core::text::same;
use crate::core::view::{Command, Place, Shape, StateFacts};

impl Engine {
    /// The facts of the present state.
    pub(super) fn facts(&self) -> Option<StateFacts> {
        self.panel.facts(self.state)
    }

    /// Is this the settings page?
    pub fn in_settings(&self) -> bool {
        match self.facts() {
            Some(f) => f.settings,
            None => false,
        }
    }

    /// Is a question open?
    pub fn asks(&self) -> bool {
        self.view.question.is_some()
    }

    /// Can the page be seen?
    pub fn page_seen(&self) -> bool {
        match self.view.shape {
            Shape::Open | Shape::Narrow => self.view.has_page && !self.shut,
            Shape::Alone | Shape::Wide => true,
        }
    }

    /// Is there a page that is folded away?
    pub(super) fn is_narrow(&self) -> bool {
        self.view.has_page && self.shut
    }

    /// Would this tab's content be seen if the page were open?
    pub(super) fn tab_is_open(&self, tab: TabId) -> bool {
        is(self.view.open_tab, tab)
    }

    /// Can the field at this place be seen?
    pub fn field_seen(&self, place: usize) -> bool {
        match self.view.fields.get(place) {
            Some(f) => match f.zone {
                Zone::Question => self.asks(),
                Zone::Page => self.page_seen(),
                Zone::Tab(t) => self.page_seen() && self.tab_is_open(t),
            },
            None => false,
        }
    }

    /// Is the field at this place one that Tab may visit?
    pub fn is_stop(&self, place: usize) -> bool {
        match self.view.fields.get(place) {
            Some(f) => {
                !f.off && self.field_seen(place) && (f.zone == Zone::Question) == self.asks()
            }
            None => false,
        }
    }

    /// The fields that Tab visits, by place, in order.
    pub fn stops(&self) -> Vec<usize> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.view.fields.len() {
            if self.is_stop(i) {
                out.push(i);
            }
            i = i.saturating_add(1);
        }
        out
    }

    /// Can this field be used? A value that is still on its way may be
    /// changed again, except in a question.
    pub fn is_ready(&self, place: usize) -> bool {
        match self.view.fields.get(place) {
            Some(f) => {
                if f.off {
                    return false;
                }
                if !f.saving {
                    return true;
                }
                f.zone != Zone::Question
                    && self
                        .memory
                        .busy_place(self.owner_of(f.zone), f.id)
                        .is_some()
            }
            None => false,
        }
    }

    /// What the values on the page belong to.
    pub fn owner(&self) -> Owner {
        if self.in_settings() {
            return Owner::Settings;
        }
        match self.view.context {
            Some(n) => Owner::Thing(n),
            None => Owner::Row(self.selected),
        }
    }

    /// What a value in this zone belongs to.
    pub(super) fn owner_of(&self, zone: Zone) -> Owner {
        match zone {
            Zone::Question => Owner::Question(self.state),
            _ => self.owner(),
        }
    }

    /// The next field for Tab, or the one before for Shift+Tab. Fields that
    /// are being saved are stepped over. `None` if there is none.
    pub fn step(&self, forward: bool) -> Option<usize> {
        let stops = self.stops();
        // Where the marker is among them; none is like "before the first".
        let mut now = match self.field {
            Some(place) => place_in(&stops, place),
            None => None,
        };
        let mut tries = 0;
        while tries < stops.len() {
            let next = around(now, stops.len(), forward);
            if let Some(place) = at(&stops, next) {
                if !self.is_saving(place) || is(self.field, place) {
                    return Some(place);
                }
            }
            now = Some(next);
            tries = tries.saturating_add(1);
        }
        None
    }

    /// Is the value at this place on its way?
    fn is_saving(&self, place: usize) -> bool {
        match self.view.fields.get(place) {
            Some(f) => f.saving,
            None => true,
        }
    }

    /// The first visible row.
    pub fn first_row(&self) -> Option<usize> {
        let mut i = 0;
        while i < self.view.rows.len() {
            if let Some(r) = self.view.rows.get(i) {
                if !r.hidden {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Is the selected row hidden?
    pub(super) fn selected_hidden(&self) -> bool {
        match self.selected {
            Some(id) => match self.view.row_place(id) {
                Some(i) => match self.view.rows.get(i) {
                    Some(r) => r.hidden,
                    None => false,
                },
                None => false,
            },
            None => false,
        }
    }

    /// The visible row after the selected one, or before it. At an end it is
    /// the selected one itself. If none is selected or it is hidden, it is
    /// the first.
    pub(super) fn neighbour(&self, down: bool) -> Option<usize> {
        let at = match self.selected {
            Some(id) => match self.view.row_place(id) {
                Some(i) if !self.selected_hidden() => i,
                _ => return self.first_row(),
            },
            None => return self.first_row(),
        };
        let mut i = at;
        loop {
            if down {
                i = i.saturating_add(1);
                if i >= self.view.rows.len() {
                    return Some(at);
                }
            } else {
                if i == 0 {
                    return Some(at);
                }
                i = i.saturating_sub(1);
            }
            if let Some(r) = self.view.rows.get(i) {
                if !r.hidden {
                    return Some(i);
                }
            }
        }
    }

    /// Can the search box be used?
    pub fn search_open(&self) -> bool {
        match &self.view.search {
            Some(s) => !s.asleep,
            None => false,
        }
    }

    /// Puts the marker into the search. If the same text stood there before a
    /// drawing, its chosen part comes back; otherwise the caret is at its
    /// end.
    pub(super) fn focus_search(&mut self) {
        // The search lies under an open question and cannot have the marker.
        if self.asks() {
            return;
        }
        self.mark_search();
        self.field = None;
        self.edit = None;
    }

    /// The same, but an edit that is open stays open for the moment: whoever
    /// calls this leaves it later, so that what was typed is told.
    pub(super) fn mark_search(&mut self) {
        if self.focus == Focus::Search || self.asks() {
            return;
        }
        self.focus = Focus::Search;
        let end = Selection::at(self.search_text.len());
        self.search_chosen = match &self.search_before {
            Some((text, chosen)) if same(text, &self.search_text) => *chosen,
            _ => end,
        };
    }

    /// The same, with this chosen part.
    pub(super) fn focus_search_at(&mut self, chosen: Selection) {
        self.focus_search();
        self.search_chosen = chosen.within(self.search_text.len());
    }

    /// After a command: the marker stays in the search.
    pub(super) fn keep_search(&mut self, chosen: Selection) {
        if self.focus == Focus::List && !self.asks() && self.search_open() {
            self.focus_search_at(chosen);
        }
    }

    /// The chosen part of the search, if the marker is there.
    pub(super) fn search_caret(&self) -> Option<Selection> {
        if self.focus == Focus::Search {
            Some(self.search_chosen)
        } else {
            None
        }
    }

    /// Where the marker is, in a way that survives a drawing.
    pub(super) fn was_at(&self) -> WasAt {
        match self.focus {
            Focus::Search => WasAt::Search,
            Focus::List => WasAt::List,
            Focus::Field => WasAt::Field(self.field_id()),
        }
    }

    /// The name of the field that has the marker.
    pub fn field_id(&self) -> Option<FieldId> {
        match self.field {
            Some(i) => match self.view.fields.get(i) {
                Some(f) => Some(f.id),
                None => None,
            },
            None => None,
        }
    }

    /// Puts the marker on a field without opening it.
    pub(super) fn focus_field(&mut self, place: Option<usize>) {
        self.focus = Focus::Field;
        self.field = place;
        self.edit = None;
    }

    /// Puts the marker into the list.
    pub(super) fn focus_list(&mut self) {
        self.focus = Focus::List;
        self.field = None;
        self.edit = None;
    }

    /// Can the command be seen? `page_open` asks as if the page were open.
    pub(super) fn command_seen(&self, command: &Command, page_open: bool) -> bool {
        let page = page_open || self.page_seen();
        match command.place {
            Place::Top | Place::Bar => true,
            Place::Row(id) => is(self.selected, id) && !self.selected_hidden(),
            Place::Page => page,
            Place::Tab(t) => page && self.tab_is_open(t),
            Place::Question => self.asks(),
        }
    }

    /// Is a command, by place, in the list of commands of the question?
    pub(super) fn in_question(&self, command: &Command) -> bool {
        command.place == Place::Question
    }

    /// The name of the row at a place.
    pub(super) fn row_id(&self, place: Option<usize>) -> Option<crate::core::ids::RowId> {
        match place {
            Some(i) => match self.view.rows.get(i) {
                Some(r) => Some(r.id),
                None => None,
            },
            None => None,
        }
    }

    /// The first command that is a primary and awake; if there is none that
    /// can be seen, the first primary of all.
    pub(super) fn primary(&self) -> Option<CommandId> {
        let mut any: Option<CommandId> = None;
        let mut i = 0;
        while i < self.view.commands.len() {
            if let Some(c) = self.view.commands.get(i) {
                if c.primary {
                    if !c.asleep && self.command_seen(c, false) {
                        return Some(c.id);
                    }
                    if any.is_none() {
                        any = Some(c.id);
                    }
                }
            }
            i = i.saturating_add(1);
        }
        any
    }

    /// What lies behind the question that is about to open.
    pub(super) fn is_behind_same(&self, behind: &Behind) -> bool {
        behind.owner == self.owner()
    }

    /// The digit, dot or arrow a key stands for inside a field.
    pub(super) fn field_key(key: crate::core::input::Key) -> Option<FieldKey> {
        use crate::core::input::Key;
        match key {
            Key::Left => Some(FieldKey::Left),
            Key::Right => Some(FieldKey::Right),
            Key::Up => Some(FieldKey::Up),
            Key::Down => Some(FieldKey::Down),
            Key::Home => Some(FieldKey::Home),
            Key::End => Some(FieldKey::End),
            Key::Backspace => Some(FieldKey::Backspace),
            Key::Char('.') => Some(FieldKey::Dot),
            Key::Char('/') => Some(FieldKey::Slash),
            Key::Char(c) => match digit(c) {
                Some(d) => Some(FieldKey::Digit(d)),
                None => None,
            },
            _ => None,
        }
    }
}

/// Where a number stands in a list.
fn place_in(list: &[usize], wanted: usize) -> Option<usize> {
    let mut i = 0;
    while i < list.len() {
        if is(at(list, i), wanted) {
            return Some(i);
        }
        i = i.saturating_add(1);
    }
    None
}

/// The place after this one in a ring of `count`, or the one before.
fn around(now: Option<usize>, count: usize, forward: bool) -> usize {
    let last = count.saturating_sub(1);
    match now {
        None if forward => 0,
        None => last,
        Some(i) if forward => {
            if i >= last {
                0
            } else {
                i.saturating_add(1)
            }
        }
        Some(0) => last,
        Some(i) => i.saturating_sub(1),
    }
}
