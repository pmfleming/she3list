//! What a key does.

use super::command::Hit;
use super::{CALM_MS, Effect, Engine, Focus, Handled, Say, Tone};
use crate::core::input::{Key, Press};
use crate::core::plain::{alike, at, is, small};
use crate::core::text::{Letter, SPACE};
use crate::core::view::{Chord, Place};

/// The key with Alt, as a command wears it.
fn with_alt(key: Key) -> Chord {
    match key {
        Key::Char(c) => Chord::Alt(small(c)),
        Key::Enter => Chord::AltEnter,
        Key::F(n) => Chord::F(n),
        _ => Chord::None,
    }
}

/// Is it ↑ or ↓?
fn is_up_or_down(key: Key) -> bool {
    matches!(key, Key::Up | Key::Down)
}

impl Engine {
    /// A key was pressed.
    pub(super) fn key(&mut self, p: Press) -> Handled {
        if matches!(p.key, Key::Modifier) {
            return Handled::ToShell;
        }
        self.alt_since = None;
        self.pointed = None;
        if self.is_second_enter(p) {
            return Handled::Used;
        }
        if let Some(handled) = self.key_of_the_panel(p) {
            return handled;
        }
        if let Some(handled) = self.key_of_the_log(p) {
            return handled;
        }
        if let Some(handled) = self.key_of_a_command(p) {
            return handled;
        }
        self.key_at_the_marker(p)
    }

    /// Is it a second Enter, meant for the question that has just closed? Any
    /// other key ends that pause.
    fn is_second_enter(&mut self, p: Press) -> bool {
        if !matches!(p.key, Key::Enter) {
            self.calm_until = 0;
            return false;
        }
        !self.asks() && !p.alt && self.now < self.calm_until
    }

    /// Ctrl and Tab, the key of a tab on the folded page, and Alt with
    /// anything.
    fn key_of_the_panel(&mut self, p: Press) -> Option<Handled> {
        let narrow_tabs = !self.asks() && self.is_narrow() && self.has_awake_tab();
        if matches!(p.key, Key::Tab) && p.ctrl {
            if narrow_tabs {
                self.open_page_on_tab();
            } else if !self.asks() {
                self.next_tab(!p.shift);
            }
            return Some(Handled::Used);
        }
        if let (true, Key::F(n)) = (narrow_tabs, p.key) {
            if self.folded_tab(Chord::F(n)) {
                self.fold(false);
            }
        }
        if p.alt && !p.ctrl {
            self.alt_key(p.key);
            return Some(Handled::Used);
        }
        None
    }

    /// The keys that close the log.
    fn key_of_the_log(&mut self, p: Press) -> Option<Handled> {
        if self.asks() {
            return None;
        }
        if self.log_is_open() && matches!(p.key, Key::F(1) | Key::Escape | Key::Left) {
            self.close_log();
            return Some(Handled::Used);
        }
        if matches!(p.key, Key::F(1)) && self.is_on_the_log_tab() {
            self.settings(None);
            return Some(Handled::Used);
        }
        None
    }

    /// Do the settings show their log?
    fn is_on_the_log_tab(&self) -> bool {
        self.in_settings()
            && self.panel.log_tab.is_some()
            && alike(self.view.open_tab, self.panel.log_tab)
    }

    /// F keys, Del, and Ctrl with a letter.
    fn key_of_a_command(&mut self, p: Press) -> Option<Handled> {
        if let Some(chord) = self.function_key(p.key) {
            return Some(match self.find_key(chord) {
                Some(hit) => {
                    self.run(hit);
                    Handled::Used
                }
                None if self.asks() => Handled::Used,
                None => Handled::ToShell,
            });
        }
        if let (true, Key::Char(c)) = (p.ctrl, p.key) {
            return Some(self.ctrl_key(small(c)));
        }
        None
    }

    /// Any other key belongs to what has the marker.
    fn key_at_the_marker(&mut self, p: Press) -> Handled {
        if self.asks() {
            return self.question_key(p);
        }
        match self.focus {
            Focus::Search => self.search_key(p),
            Focus::Field if self.edit.is_some() => self.editing_key(p),
            _ => self.browsing_key(p),
        }
    }

    /// Is there a tab that can be opened?
    fn has_awake_tab(&self) -> bool {
        let mut i = 0;
        while i < self.view.tabs.len() {
            if let Some(t) = self.view.tabs.get(i) {
                if t.asleep.is_none() {
                    return true;
                }
            }
            i = i.saturating_add(1);
        }
        false
    }

    /// Is this the log of a stand-alone panel?
    fn log_is_open(&self) -> bool {
        is(self.panel.log, self.state)
    }

    /// F keys, and Del where it is not needed for typing.
    fn function_key(&self, key: Key) -> Option<Chord> {
        match key {
            Key::F(n) => Some(Chord::F(n)),
            Key::Delete if self.edit.is_none() && self.focus != Focus::Search => Some(Chord::Del),
            _ => None,
        }
    }

    /// Ctrl+Tab in the narrow list: the page opens and names its tab.
    fn open_page_on_tab(&mut self) {
        self.fold(false);
        if let Some(id) = self.view.open_tab {
            if let Some(i) = self.view.tab_place(id) {
                if let Some(t) = at(&self.view.tabs, i) {
                    if t.asleep.is_none() {
                        self.say(Say::Own(t.name), Tone::Plain);
                    }
                }
            }
        }
    }

    /// Alt and a key: a command, or nothing at all.
    fn alt_key(&mut self, key: Key) {
        let chord = with_alt(key);
        if let Some(hit) = self.find_key(chord) {
            self.run(hit);
            return;
        }
        if self.asks() || !self.is_narrow() || chord == Chord::AltEnter {
            return;
        }
        // Two presses: the first opens the page and names the command. Only
        // what Enter does, and what is marked so, acts at once.
        let Some(place) = self.find_folded(chord) else {
            return;
        };
        let Some(c) = at(&self.view.commands, place) else {
            return;
        };
        if c.primary || c.direct {
            self.run(Hit::Command(place));
            return;
        }
        self.name_folded(place);
    }

    /// The first of two presses.
    fn name_folded(&mut self, place: usize) {
        let Some(c) = at(&self.view.commands, place) else {
            return;
        };
        self.fold(false);
        let say = match (c.asleep, c.why) {
            (true, Some(why)) => Say::Own(why),
            _ => {
                let mut name = c.name;
                if let Some(h) = c.holding {
                    if let (true, Some(on)) = (h.on, h.name_on) {
                        name = on;
                    }
                }
                Say::CommandKey { name, key: c.key }
            }
        };
        self.say(say, Tone::Why);
    }

    /// Ctrl and a letter.
    fn ctrl_key(&mut self, c: Letter) -> Handled {
        let chord = Chord::Ctrl(c);
        if let Some(hit) = self.find_key(chord) {
            self.run(hit);
            return Handled::Used;
        }
        if !self.asks() && self.is_narrow() {
            if let Some(place) = self.find_folded(chord) {
                self.name_folded(place);
                return Handled::Used;
            }
        }
        Handled::ToShell
    }

    /// The primary of the question that can be seen.
    fn question_primary(&self) -> Option<usize> {
        let mut i = 0;
        while i < self.view.commands.len() {
            if let Some(c) = self.view.commands.get(i) {
                if c.primary && c.place == Place::Question {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Enter in a question.
    fn submit(&mut self) {
        if self.refuse() {
            return;
        }
        let Some(place) = self.question_primary() else {
            return;
        };
        let Some(c) = at(&self.view.commands, place) else {
            return;
        };
        if c.asleep {
            if let Some(why) = c.why {
                self.say(Say::Own(why), Tone::Why);
            }
            return;
        }
        self.edit = None;
        self.calm_until = self.now.saturating_add(CALM_MS);
        self.run_command(place);
    }

    /// A key while a question is open. Nothing leaves it.
    fn question_key(&mut self, p: Press) -> Handled {
        let Some(q) = self.view.question else {
            return Handled::Used;
        };
        match p.key {
            Key::Escape => {
                self.edit = None;
                self.todo.push(super::Then::Go(q.esc));
                self.todo.push(super::Then::Answer);
                self.tell(Effect::Cancelled);
                return Handled::Used;
            }
            Key::Enter if p.ctrl => {
                self.submit();
                return Handled::Used;
            }
            Key::Tab => {
                if let Some(next) = self.step(!p.shift) {
                    self.edit = None;
                    self.enter(next);
                }
                return Handled::Used;
            }
            _ => {}
        }
        let switch = self.on_switch();
        if let (Key::Char(SPACE), Some(place)) = (p.key, switch) {
            self.flip(place);
            return Handled::Used;
        }
        if matches!(p.key, Key::Enter) && !p.shift {
            match q.firm {
                Some(why) => self.say(Say::Own(why), Tone::Why),
                None => self.submit(),
            }
            return Handled::Used;
        }
        if self.edit.is_some() {
            return self.key_in_field(p, true);
        }
        Handled::Used
    }

    /// The switch that has the marker.
    fn on_switch(&self) -> Option<usize> {
        match self.field {
            Some(place) => match self.view.fields.get(place) {
                Some(f) if f.control.is_switch() => Some(place),
                _ => None,
            },
            None => None,
        }
    }

    /// A key for the open field itself.
    fn key_in_field(&mut self, p: Press, in_question: bool) -> Handled {
        let Some(place) = self.field else {
            return Handled::Used;
        };
        let Some(f) = self.view.fields.get(place) else {
            return Handled::Used;
        };
        if f.control.is_words() {
            if !in_question || !is_up_or_down(p.key) || f.control.is_note() {
                return Handled::ToText;
            }
            return Handled::Used;
        }
        if f.control.is_own() {
            let effect = Effect::OwnKey {
                field: f.id,
                key: p.key,
                shift: p.shift,
            };
            self.tell(effect);
            return Handled::Used;
        }
        if let Some(key) = Engine::field_key(p.key) {
            self.edit_key(place, key, p.shift);
        }
        Handled::Used
    }

    /// A key while the marker is in the search.
    fn search_key(&mut self, p: Press) -> Handled {
        match p.key {
            Key::Down => {
                if let Some(row) = self.row_id(self.first_row()) {
                    self.pick_row(row, Focus::List);
                }
                Handled::Used
            }
            Key::Up => Handled::Used,
            Key::Escape => {
                let filtered = self.memory.only.is_some() && is(self.panel.nothing, self.state);
                if !self.search_text.is_empty() || !self.memory.query.is_empty() || filtered {
                    self.clear_search();
                    return Handled::Used;
                }
                self.run_marked(true)
            }
            Key::Tab => {
                let next = self.step(!p.shift);
                if self.first_row().is_some() {
                    self.focus_list();
                } else if next.is_some() {
                    self.focus_field(next);
                }
                Handled::Used
            }
            Key::Enter => {
                if self.in_settings() {
                    self.settings(None);
                } else {
                    self.run_primary();
                }
                Handled::Used
            }
            _ => Handled::ToText,
        }
    }

    /// Runs the command that is marked for Esc, or for Space. Without one the
    /// key goes to the shell.
    fn run_marked(&mut self, esc: bool) -> Handled {
        let mut i = 0;
        while i < self.view.commands.len() {
            if let Some(c) = self.view.commands.get(i) {
                if (esc && c.on_esc) || (!esc && c.on_space) {
                    self.run_command(i);
                    return Handled::Used;
                }
            }
            i = i.saturating_add(1);
        }
        Handled::ToShell
    }

    /// A key while a field is edited.
    fn editing_key(&mut self, p: Press) -> Handled {
        let Some(place) = self.field else {
            return Handled::Used;
        };
        match p.key {
            Key::Tab => {
                let drops = self.tab_drops_at(place);
                self.todo.push(super::Then::NextField {
                    from: place,
                    drawing: self.drawing,
                    forward: !p.shift,
                });
                if drops {
                    self.drop_edit();
                } else {
                    self.save();
                }
                Handled::Used
            }
            Key::Enter if !p.shift => {
                self.save();
                Handled::Used
            }
            Key::Escape => {
                self.drop_edit();
                Handled::Used
            }
            _ => self.key_in_field(p, false),
        }
    }

    /// Why nothing on this page can be changed.
    fn why_no_field(&self) -> Say {
        let mut i = 0;
        while i < self.view.fields.len() {
            if let Some(f) = self.view.fields.get(i) {
                if let (Some(why), true) = (f.why, self.field_seen(i)) {
                    return Say::Own(why);
                }
            }
            i = i.saturating_add(1);
        }
        Say::NothingToChange
    }

    /// Enter, or Space on a switch: opens or flips the field that has the
    /// marker; in the list it goes where the row leads, or does the primary.
    fn enter_field_or_act(&mut self) {
        if let (Focus::Field, Some(place)) = (self.focus, self.field) {
            if self.on_switch().is_some() {
                self.flip(place);
            } else {
                self.enter(place);
            }
            return;
        }
        let enter = match self.selected {
            Some(id) => match self.view.row_place(id) {
                Some(i) => match self.view.rows.get(i) {
                    Some(r) => r.enter,
                    None => None,
                },
                None => None,
            },
            None => None,
        };
        match enter {
            Some(goto) => self.go(goto),
            None => self.run_primary(),
        }
    }

    /// A key while the marker is in the list, or rests on a field.
    fn browsing_key(&mut self, p: Press) -> Handled {
        let on_field = self.focus == Focus::Field;
        match p.key {
            Key::Tab => {
                if self.shut {
                    self.say(Say::OpenThePage, Tone::Why);
                    return Handled::Used;
                }
                match self.step(!p.shift) {
                    Some(next) => {
                        self.focus_field(Some(next));
                        self.hush();
                    }
                    None => {
                        let say = self.why_no_field();
                        self.say(say, Tone::Why);
                    }
                }
                return Handled::Used;
            }
            Key::Enter => {
                self.enter_field_or_act();
                return Handled::Used;
            }
            Key::Char(SPACE) if on_field && self.on_switch().is_some() => {
                self.enter_field_or_act();
                return Handled::Used;
            }
            Key::Escape | Key::Char(SPACE)
                if !on_field && self.run_marked(matches!(p.key, Key::Escape)) == Handled::Used =>
            {
                return Handled::Used;
            }
            Key::Escape | Key::Left if self.in_settings() => {
                self.settings(None);
                return Handled::Used;
            }
            Key::Escape | Key::Left => {
                if on_field && self.first_row().is_some() {
                    self.focus_list();
                } else if self.first_row().is_some() && self.page_can_fold() {
                    self.fold(true);
                } else if matches!(p.key, Key::Escape) {
                    // Nothing is left to close but the panel itself.
                    return Handled::ToShell;
                }
                return Handled::Used;
            }
            Key::Right => {
                self.fold(false);
                return Handled::Used;
            }
            Key::Down | Key::Up => {
                self.walk(matches!(p.key, Key::Down));
                return Handled::Used;
            }
            Key::PageDown | Key::PageUp => {
                self.tell(Effect::ScrollPage(matches!(p.key, Key::PageDown)));
                return Handled::Used;
            }
            _ => {}
        }
        if let (Key::Char(_), false, true) = (p.key, p.meta, self.search_open()) {
            self.focus_search();
            return Handled::ToText;
        }
        Handled::ToShell
    }

    /// ↑ and ↓ in the list. ↑ on the first row goes to the search.
    fn walk(&mut self, down: bool) {
        let Some(first) = self.first_row() else {
            return;
        };
        let on_first = match self.selected {
            Some(id) => self.selected_hidden() || is(self.view.row_place(id), first),
            None => true,
        };
        if !down && on_first && self.focus == Focus::List {
            if self.search_open() {
                self.focus_search();
            }
            return;
        }
        if let Some(row) = self.row_id(self.neighbour(down)) {
            self.pick_row(row, Focus::List);
        }
    }
}
