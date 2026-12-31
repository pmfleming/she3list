//! The panel's settings and the log, which lie over everything and give it
//! back.

use super::{BehindLog, Carried, Effect, Engine, Focus, Goto, Left, Say, TabId, Then, Tone, WasAt};
use crate::core::memory::BehindSettings;
use crate::core::plain::{alike, at, is};
use crate::core::view::Role;

impl Engine {
    /// Does this drawing have the button for the settings?
    fn has_settings_button(&self) -> bool {
        let mut i = 0;
        while i < self.view.commands.len() {
            if let Some(c) = self.view.commands.get(i) {
                if c.role == Role::Settings {
                    return true;
                }
            }
            i = i.saturating_add(1);
        }
        false
    }

    /// Opens the settings, on a tab if one is asked for. If they are open
    /// already, and on that tab, it closes them.
    pub(super) fn settings(&mut self, tab: Option<TabId>) {
        let Some(id) = self.panel.settings() else {
            return;
        };
        if !self.has_settings_button() {
            return;
        }
        if self.in_settings() && (tab.is_none() || alike(self.view.open_tab, tab)) {
            self.leave();
            let said = self.left_word();
            let to = self.home_after_settings();
            self.todo.push(Then::SettingsLeft { said });
            self.go(Goto::State(to));
            return;
        }
        if self.in_settings() {
            if let Some(tab) = tab {
                self.settings_tab(tab);
            }
            return;
        }
        let from = match self.facts() {
            Some(f) if f.service => self.home(),
            _ => self.state,
        };
        self.give_up_waiting();
        self.memory.settings = BehindSettings {
            from: Some(from),
            at: Some(self.was_at()),
            open: self.grab(),
            caret: self.search_caret(),
        };
        self.edit = None;
        if let Some(tab) = tab {
            self.todo.push(Then::SettingsTab(tab));
        }
        self.go(Goto::State(id));
    }

    /// An edit that still waits behind settings that were left some other way
    /// is overwritten now.
    fn give_up_waiting(&mut self) {
        if let Some(c) = self.memory.settings.open.take() {
            if c.draft != c.before {
                self.tell(Effect::DraftLost(c.field));
            }
        }
    }

    /// Shows a tab of the settings.
    pub(super) fn settings_tab(&mut self, tab: TabId) {
        // The original takes the marker away from an open edit: question 19.
        if self.is_changed() {
            if let Some(id) = self.field_id() {
                self.tell(Effect::DraftLost(id));
            }
        }
        let owner = self.owner();
        self.memory.keep_tab(owner, tab);
        self.view.open_tab = Some(tab);
        self.focus_first_stop();
    }

    /// Puts the marker on the first field that Tab would visit.
    pub(super) fn focus_first_stop(&mut self) {
        let first = at(&self.stops(), 0);
        self.focus_field(first);
    }

    /// The settings are closed: everything comes back.
    pub(super) fn settings_left(&mut self, said: Option<Left>) {
        let open = self.memory.settings.open.take();
        let caret = self.memory.settings.caret.take();
        let shut = is(self.memory.shut, true);
        let mut resumed = false;
        if let Some(c) = &open {
            resumed = !shut && self.resume(c);
        }
        if !resumed {
            match self.memory.settings.at {
                Some(WasAt::Search) if self.search_open() => match caret {
                    Some(at) => self.focus_search_at(at),
                    None => self.focus_search(),
                },
                Some(WasAt::Field(Some(id))) if !shut => {
                    if let Some(place) = self.view.any_field(id) {
                        if self.field_seen(place) {
                            self.focus_field(Some(place));
                        }
                    }
                }
                _ => {}
            }
        }
        match (open, said) {
            (Some(c), _) if self.edit.is_none() => {
                self.say(Say::Unchanged(c.name), Tone::Plain);
                if c.draft != c.before {
                    self.just_left = Some(Left {
                        field: c.field,
                        name: c.name,
                    });
                }
            }
            (Some(c), said) => {
                // A question lies here now, and the draft is not in it.
                if !resumed && c.draft != c.before {
                    self.tell(Effect::DraftLost(c.field));
                }
                if let Some(l) = said {
                    self.say_left(l);
                }
            }
            (None, Some(l)) => self.say_left(l),
            _ => {}
        }
    }

    /// F1: what the bar has said.
    pub(super) fn open_log(&mut self) {
        if self.panel.settings().is_some() && !self.asks() && self.has_settings_button() {
            self.settings(self.panel.log_tab);
            return;
        }
        match self.panel.log {
            Some(state) => {
                let field = if self.focus == Focus::Field {
                    self.field_id()
                } else {
                    None
                };
                let open = match self.draft_behind_the_log() {
                    // It was there first. What is open now is left, with a word.
                    Some(c) => {
                        self.leave();
                        if let Some(l) = self.left_word() {
                            self.todo.push(Then::SayLeft(l));
                        }
                        Some(c)
                    }
                    None => self.grab(),
                };
                self.memory.log = Some(BehindLog { open, field });
                self.edit = None;
                self.go(Goto::State(state));
            }
            None => {
                self.tell(Effect::OpenLog);
                self.say(Say::LogOpens, Tone::Ok);
            }
        }
    }

    /// Takes the changed draft that still waits behind the log, if there is one.
    fn draft_behind_the_log(&mut self) -> Option<Carried> {
        match self.memory.log.take() {
            Some(BehindLog { open: Some(c), .. }) if c.draft != c.before => Some(c),
            _ => None,
        }
    }

    /// Closes the log of a stand-alone panel.
    pub(super) fn close_log(&mut self) {
        let behind = self.memory.log.take();
        self.todo.push(Then::LogLeft(behind));
        self.go(Goto::Back);
    }

    /// The log is closed: the field and the open edit come back.
    pub(super) fn log_left(&mut self, behind: Option<BehindLog>) {
        let Some(b) = behind else {
            return;
        };
        if let Some(c) = &b.open {
            if self.resume(c) {
                return;
            }
        }
        // An edit that came along from the log keeps the marker.
        if let (Some(id), None) = (b.field, &self.edit) {
            if let Some(place) = self.view.any_field(id) {
                self.focus_field(Some(place));
            }
        }
        // It cannot come back here, so it goes on waiting.
        self.memory.log = Some(BehindLog {
            open: b.open,
            field: None,
        });
    }
}
