//! The search, the rows it finds, and choosing one.

use super::{Effect, Engine, Focus, Left, RowId, Say, Selection, StateId, Text, Then, Tone};
use crate::core::find::{Ask, rank, sift};
use crate::core::plain::is;
use crate::core::text::{copy, same, words};

impl Engine {
    /// Where "nothing found" leads back to.
    pub(super) fn home_after_nothing(&self) -> StateId {
        match self.view.homes.after_nothing {
            Some(s) => s,
            None => self.home(),
        }
    }

    /// The panel's first state.
    pub(super) fn home(&self) -> StateId {
        self.panel.home().unwrap_or(self.state)
    }

    /// Where the settings lead back to.
    pub(super) fn home_after_settings(&self) -> StateId {
        let to = match (self.view.homes.after_settings, self.memory.settings.from) {
            (Some(s), _) => s,
            (None, Some(s)) => s,
            (None, None) => self.home(),
        };
        // It is looked up again: the settings may have let something in.
        if is(self.panel.nothing, to) {
            self.home_after_nothing()
        } else {
            to
        }
    }

    /// Shows and hides the rows. `quiet` is for changes that are not the
    /// search's own: then the text box follows what is looked for. Returns
    /// how many rows are shown.
    pub(super) fn sift(&mut self, quiet: bool) -> usize {
        let rest = quiet && self.memory.rest;
        if quiet
            && self.view.search.is_some()
            && self.memory.searching()
            && !same(&self.search_text, &self.memory.query)
        {
            self.search_text = if rest {
                Vec::new()
            } else {
                copy(&self.memory.query)
            };
            self.search_chosen = Selection::at(self.search_text.len());
        }
        if self.view.rows.is_empty() {
            return 0;
        }
        let looked_for = if rest {
            Vec::new()
        } else {
            words(&self.memory.folded)
        };
        if self.panel.ranked {
            rank(&mut self.view.rows, &looked_for);
        }
        let shown = sift(
            &mut self.view.rows,
            Ask {
                words: &looked_for,
                only: if rest { None } else { self.memory.only },
                keep: if quiet && self.panel.stays {
                    self.memory.stays
                } else {
                    None
                },
            },
        );
        if quiet
            && shown > 0
            && self.selected_hidden()
            && !self.in_settings()
            && !self.asks()
            && !self.memory.rest
        {
            self.after.push(Then::Reselect(self.focus));
        }
        if !quiet {
            self.tell(Effect::Sifted(shown));
        }
        shown
    }

    /// If the chosen row is hidden, the first visible one is chosen.
    pub(super) fn reselect(&mut self, to: Focus) {
        if self.selected_hidden() {
            if let Some(row) = self.row_id(self.first_row()) {
                let to = if self.focus == Focus::Search {
                    Focus::Search
                } else {
                    to
                };
                // The drawing of that row covers what was just said, as in the
                // original: question 20.
                if let Some(l) = self.just_left.take() {
                    self.tell(Effect::DraftLost(l.field));
                }
                self.pick_row(row, to);
            }
        }
    }

    /// Says that a changed field was left as it was.
    pub(super) fn say_left(&mut self, left: Left) {
        self.say(Say::Unchanged(left.name), Tone::Plain);
        self.just_left = Some(left);
    }

    /// An edit that waited behind the settings and is given up now.
    pub(super) fn lost(&mut self) -> Option<Left> {
        if !self.in_settings() {
            return None;
        }
        match self.memory.settings.open.take() {
            Some(c) => Some(Left {
                field: c.field,
                name: c.name,
            }),
            None => None,
        }
    }

    /// Chooses a row. The marker goes to `to`, which is the list or the
    /// search.
    pub(super) fn pick_row(&mut self, row: RowId, to: Focus) {
        let Some(place) = self.view.row_place(row) else {
            return;
        };
        let leads_to = self.row_leads_to(place);
        self.leave();
        let waited = self.lost();
        let left = if waited.is_some() {
            waited
        } else {
            self.left_word()
        };
        self.selected = Some(row);
        self.memory.row = Some(row);
        if self.memory.rest {
            self.memory.rest = false;
            self.memory.query = Vec::new();
            self.memory.folded = Vec::new();
            self.memory.only = None;
        }
        if self.panel.stays && !is(self.memory.stays, row) {
            self.memory.stays = Some(row);
            if self.memory.searching() {
                self.sift(true);
            }
        }
        self.todo.push(Then::RowTold {
            row,
            leads_to,
            to,
            left,
        });
        self.todo.push(Then::Answer);
        self.tell(Effect::Row(row));
    }

    /// The panel has seen the choice. The row's own drawing comes next, if it
    /// has one.
    pub(super) fn row_told(
        &mut self,
        row: RowId,
        leads_to: Option<StateId>,
        to: Focus,
        left: Option<Left>,
    ) {
        match leads_to {
            Some(state) => {
                self.todo.push(Then::RowDrawn { row, to, left });
                self.show(state);
            }
            None => self.row_done(to, left),
        }
    }

    /// The drawing of a chosen row is there.
    pub(super) fn row_drawn(&mut self, row: RowId, to: Focus, left: Option<Left>) {
        self.selected = if self.view.row_place(row).is_some() {
            Some(row)
        } else {
            self.row_id(self.first_row())
        };
        self.row_done(to, left);
    }

    /// The row is chosen.
    pub(super) fn row_done(&mut self, to: Focus, left: Option<Left>) {
        if to == Focus::Search {
            self.edit = None;
            self.focus_search();
        } else {
            self.focus_list();
        }
        if let Some(l) = left {
            self.say_left(l);
        }
    }

    /// The hand goes into the search box.
    pub(super) fn go_into_search(&mut self) {
        if self.focus == Focus::Search || self.asks() || !self.search_open() {
            return;
        }
        self.leave();
        self.focus_search();
    }

    /// The search box was typed into.
    pub(super) fn search_typed(&mut self, text: Text, folded: Text, chosen: Selection) {
        if self.asks() || !self.search_open() {
            return;
        }
        self.go_into_search();
        self.search_chosen = chosen.within(text.len());
        self.search_text = copy(&text);
        self.memory.rest = false;
        self.memory.query = text;
        self.memory.folded = folded;
        self.look_up();
    }

    /// Empties the search. The filter goes too if the search was empty.
    pub(super) fn clear_search(&mut self) {
        if self.memory.query.is_empty() {
            self.memory.only = None;
        }
        self.memory.query = Vec::new();
        self.memory.folded = Vec::new();
        self.search_text = Vec::new();
        self.search_chosen = Selection::at(0);
        self.look_up();
    }

    /// What is looked for has changed.
    pub(super) fn look_up(&mut self) {
        self.memory.stays = None;
        if self.in_settings() {
            // Typing goes on with the list.
            let to = self.home_after_settings();
            let lost = self.lost();
            self.todo.push(Then::SearchHome { lost });
            self.show(to);
        } else {
            self.search_home(None);
        }
    }

    /// The settings are closed; the search goes on.
    pub(super) fn search_home(&mut self, lost: Option<Left>) {
        if let Some(l) = lost {
            self.after.push(Then::SayLeft(l));
        }
        self.mark_search();
        if is(self.panel.nothing, self.state) {
            let had = self.memory.searching();
            self.todo.push(Then::SearchAgain { had });
            self.show(self.home_after_nothing());
        } else {
            self.search_now();
        }
    }

    /// "Nothing found" is closed; the search goes on.
    pub(super) fn search_again(&mut self, had: bool) {
        self.mark_search();
        if had {
            self.search_now();
        } else {
            self.leave_for_search();
        }
    }

    /// An edit that a drawing has opened by itself is left if the marker is
    /// in the search.
    fn leave_for_search(&mut self) {
        if self.focus == Focus::Search {
            self.leave();
            self.field = None;
        }
    }

    /// The search itself.
    pub(super) fn search_now(&mut self) {
        let shown = self.sift(false);
        if let Some(nothing) = self.panel.nothing {
            let stays = match self.facts() {
                Some(f) => f.stay,
                None => false,
            };
            if shown == 0 && !stays && self.memory.searching() && !self.view.rows.is_empty() {
                self.todo.push(Then::IntoSearch);
                self.show(nothing);
                return;
            }
        }
        if let Some(first) = self.row_id(self.first_row()) {
            let best = self.panel.ranked && !self.memory.query.is_empty();
            if self.selected_hidden() || (best && !is(self.selected, first)) {
                let to = self.focus;
                self.pick_row(first, to);
            }
        }
        self.leave_for_search();
        self.memory.stays = self.selected;
    }

    /// The state that is drawn when the row at a place is chosen.
    fn row_leads_to(&self, place: usize) -> Option<StateId> {
        match self.view.rows.get(place) {
            Some(r) => r.leads_to,
            None => None,
        }
    }
}
