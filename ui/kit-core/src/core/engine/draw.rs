//! From one drawing to the next.

use super::{
    Behind, Counting, Effect, Engine, Focus, Goto, Say, Selection, StateId, Then, Tone, View, WasAt,
};
use crate::core::field::{Value, Zone};
use crate::core::find::show_all;
use crate::core::ids::FieldId;
use crate::core::memory::{Carried, Owner};
use crate::core::plain::{at, is};
use crate::core::text::copy;
use crate::core::view::{Service, Shape};

impl Engine {
    /// Asks for a drawing. A state the panel does not have is ignored.
    pub(super) fn show(&mut self, state: StateId) {
        if self.panel.facts(state).is_some() {
            self.todo.push(Then::Drawing(state));
            self.tell(Effect::Show(state));
        }
    }

    /// Goes to a state, so that "back" leads here again.
    pub(super) fn go(&mut self, goto: Goto) {
        let dialog = self.asks();
        let target = match goto {
            Goto::Back => match self.back.take() {
                Some(s) => s,
                None => self.home(),
            },
            Goto::State(s) => {
                if !dialog {
                    self.back = Some(self.state);
                }
                s
            }
        };
        if !dialog {
            if self.selected.is_some() {
                self.memory.row = self.selected;
            }
            self.memory.rest = match self.panel.facts(target) {
                Some(f) => f.any,
                None => false,
            };
            // A command never moves the caret out of the search.
            if let Some(chosen) = self.search_caret() {
                self.todo.push(Then::KeepSearch(chosen));
            }
        }
        self.show(target);
    }

    /// A drawing has come. Everything that is remembered is put into it.
    pub(super) fn drawn(&mut self, state: StateId, view: View) {
        let in_hand = self.in_hand.take();
        let mut open = self.grab();
        let refused = self.refused_values(&open);
        if self.focus == Focus::Search {
            self.search_before = Some((copy(&self.search_text), self.search_chosen));
        }
        let was = self.state;
        let asked = self.asks();
        let asks = view.question.is_some();
        // The hand goes on when its page is drawn anew. Another page ends its gesture.
        let held = self.gesture;
        let same_page = state == was && asks == asked;
        if !same_page {
            self.end_gesture();
        }
        if asks && !asked {
            self.put_behind(in_hand, open.take());
        }

        self.state = state;
        self.view = view;
        self.drawing = self.drawing.wrapping_add(1);
        self.field = None;
        self.edit = None;
        self.sent = None;
        self.pointed = None;
        self.hush();
        self.lent = false;
        self.laid = None;
        self.alt_since = None;
        self.search_text = self.drawn_text();
        self.search_chosen = Selection::at(self.search_text.len());
        self.counting = match self.view.countdown {
            Some(c) => Some(Counting {
                left: c.seconds,
                next: self.now.saturating_add(1000),
                ended: false,
            }),
            None => None,
        };
        self.draw_shape(asks);
        self.draw_rows();
        self.draw_service();
        self.fill_fields();
        self.fill_commands();
        let owner = self.owner();
        if let Some(tab) = self.memory.tab(owner) {
            if self.is_awake_tab(tab) {
                self.view.open_tab = Some(tab);
            }
        }

        if asks {
            self.focus_field(None);
            if let Some(first) = self.first_of_question() {
                self.enter(first);
            }
        } else if !self.in_settings() && self.first_row().is_some() {
            self.focus_list();
        } else {
            self.focus_first_stop();
        }
        if self.begins_in_search() && !asks {
            self.focus_search();
        }

        // What a question, or this drawing, has to give back.
        let mut resume = None;
        let mut caret = None;
        if !asks {
            match self.behind.take() {
                Some(b) if asked => {
                    let shut = is(self.memory.shut, true);
                    let same = self.is_behind_same(&b);
                    if matches!(b.at, WasAt::Search) && self.search_open() {
                        caret = Some(b.caret.unwrap_or(self.search_chosen));
                        self.tell_lost(&b.open);
                    } else if b.open.is_some() && same && !shut {
                        resume = b.open;
                    } else {
                        self.tell_lost(&b.open);
                        if let WasAt::Field(Some(id)) = b.at {
                            if same && !shut {
                                self.focus_seen(id);
                            }
                        }
                    }
                }
                _ => resume = open,
            }
            if let Some((say, tone)) = self.later.take() {
                self.after.push(Then::SayLater(say, tone));
            }
        }
        self.sift(true);
        if let Some(at) = caret {
            self.focus_search_at(at);
        }
        if let Some(id) = self.view.start_on {
            if let Some(place) = self.view.any_field(id) {
                self.enter(place);
            }
        }

        if let Some(nothing) = self.finds_nothing() {
            self.tell_lost(&resume);
            self.tell_refused(&refused);
            self.todo.push(Then::IntoSearch);
            self.show(nothing);
            return;
        }
        if let Some(c) = &resume {
            self.edit = None;
            // What was open beneath a question has waited there.
            self.resume_or_tell(c, asked);
        }
        if same_page {
            self.gesture = held;
        }
        self.tell_refused(&refused);
        self.tell(Effect::IsShown { now: state, was });
    }

    /// Tells the panel of a changed draft that finds no place any more.
    pub(super) fn tell_lost(&mut self, open: &Option<Carried>) {
        if let Some(c) = open {
            if c.draft != c.before {
                self.tell(Effect::DraftLost(c.field));
            }
        }
    }

    /// Keeps what a question is about to cover. What a command has taken along
    /// goes before an edit that the panel has opened since.
    fn put_behind(&mut self, in_hand: Option<Carried>, open: Option<Carried>) {
        let open = if in_hand.is_some() {
            self.tell_lost(&open);
            in_hand
        } else {
            open
        };
        let owner = match &open {
            Some(c) => c.owner,
            None => self.owner(),
        };
        self.behind = Some(Behind {
            at: self.was_at(),
            owner,
            open,
            caret: self.search_caret(),
        });
    }

    /// Refused values that are still shown. A drawing makes them disappear,
    /// but for the one in the open edit, if that one comes along.
    fn refused_values(&self, open: &Option<Carried>) -> Vec<FieldId> {
        let along = match open {
            Some(c) if c.draft != c.before && !c.mixed => self.field,
            _ => None,
        };
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.view.fields.len() {
            if let Some(f) = self.view.fields.get(i) {
                if f.good.is_some() && f.zone != Zone::Question && !is(along, i) {
                    out.push(f.id);
                }
            }
            i = i.saturating_add(1);
        }
        out
    }

    /// Tells the panel which refused values are gone.
    fn tell_refused(&mut self, refused: &[FieldId]) {
        let mut i = 0;
        while i < refused.len() {
            if let Some(id) = refused.get(i) {
                self.tell(Effect::DraftLost(*id));
            }
            i = i.saturating_add(1);
        }
    }

    /// Is the page folded away in this drawing?
    fn draw_shape(&mut self, asks: bool) {
        let narrow = self.view.shape == Shape::Narrow;
        if self.memory.shut.is_none() {
            self.memory.shut = Some(narrow);
        }
        let can_fold = self.view.has_page && (narrow || self.view.shape == Shape::Open);
        self.shut = if can_fold {
            is(self.memory.shut, true) && !asks && !self.in_settings()
        } else {
            narrow
        };
    }

    /// Finds the selected row of this drawing.
    fn draw_rows(&mut self) {
        show_all(&mut self.view.rows);
        self.selected = match self.view.selected {
            Some(id) if self.view.row_place(id).is_some() => Some(id),
            _ => None,
        };
        if self.selected.is_none() && !self.view.no_selection {
            self.selected = match self.memory.row {
                Some(id) if self.view.row_place(id).is_some() => Some(id),
                _ => self.row_id(self.first_row()),
            };
        }
    }

    /// Puts the service message over this drawing.
    fn draw_service(&mut self) {
        let look = self.view.bar.look;
        if !look.asleep && look.goto.is_none() && !self.view.rows.is_empty() {
            if let Some(refresh) = self.panel.refresh {
                self.view.bar.look.goto = Some(Goto::State(refresh));
            }
        }
        if let Some(facts) = self.facts() {
            if facts.service {
                self.memory.service = Some(Service {
                    says: self.view.bar.says,
                    tone: match self.view.bar.tone {
                        Tone::Busy => Tone::Busy,
                        Tone::Warn => Tone::Warn,
                        _ => Tone::Err,
                    },
                    goto: self.view.bar.look.goto,
                });
                self.lent = true;
            }
            if facts.alone {
                self.memory.service = None;
            }
        }
        self.lend();
    }

    /// F5 follows the service message.
    pub(super) fn lend(&mut self) {
        if self.view.countdown.is_some() {
            return;
        }
        if let Some(s) = self.memory.service {
            if s.goto.is_some() {
                self.view.bar.look.goto = s.goto;
            }
            self.view.bar.look.asleep = s.tone == Tone::Busy;
            self.laid = Some(s);
        }
    }

    /// Fills the fields with what was saved.
    fn fill_fields(&mut self) {
        let owner = self.owner();
        let settings = self.in_settings();
        let count = self.view.fields.len();
        let mut i = 0;
        while i < count {
            self.fill_field(i, owner, settings);
            i = i.saturating_add(1);
        }
    }

    /// What the field with this name holds since it was last saved.
    pub(super) fn kept(&self, owner: Owner, id: FieldId, settings: bool) -> Option<Value> {
        if settings && is(self.panel.only, id) {
            return Some(super::edit::kind_value(self.memory.only));
        }
        self.memory.value(owner, id)
    }

    /// Fills one field.
    fn fill_field(&mut self, place: usize, owner: Owner, settings: bool) {
        let Some(f) = self.view.fields.get(place) else {
            return;
        };
        let id = f.id;
        let asks = f.zone == Zone::Question;
        let value = self.kept(owner, id, settings);
        let saving = self.memory.busy_place(owner, id).is_some();
        if let Some(f) = self.view.fields.get_mut(place) {
            f.good = None;
            f.fresh = false;
            if asks {
                return;
            }
            if let Some(v) = value {
                f.control.put(v);
                f.mixed = false;
            }
            if saving {
                f.saving = true;
            }
        }
    }

    /// Sets the commands that hold.
    fn fill_commands(&mut self) {
        let owner = self.owner();
        let count = self.view.commands.len();
        let mut i = 0;
        while i < count {
            self.fill_command(i, owner);
            i = i.saturating_add(1);
        }
    }

    /// Sets one command that holds.
    fn fill_command(&mut self, place: usize, owner: Owner) {
        let Some(c) = at(&self.view.commands, place) else {
            return;
        };
        if let Some(on) = self.memory.is_pressed(owner, c.id) {
            self.hold_command(place, on);
        }
    }

    /// Is there such a tab, and can it be opened?
    fn is_awake_tab(&self, tab: crate::core::ids::TabId) -> bool {
        match self.view.tab_place(tab) {
            Some(i) => match self.view.tabs.get(i) {
                Some(t) => t.asleep.is_none(),
                None => false,
            },
            None => false,
        }
    }

    /// The field a question begins with.
    fn first_of_question(&self) -> Option<usize> {
        let mut i = 0;
        while i < self.view.fields.len() {
            if let Some(f) = self.view.fields.get(i) {
                if f.first && f.zone == Zone::Question {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        at(&self.stops(), 0)
    }

    /// Does this state begin in the search?
    fn begins_in_search(&self) -> bool {
        match self.facts() {
            Some(f) => f.in_search,
            None => false,
        }
    }

    /// The state for "nothing found", if the search finds nothing here.
    fn finds_nothing(&self) -> Option<StateId> {
        let (Some(nothing), Some(facts)) = (self.panel.nothing, self.facts()) else {
            return None;
        };
        if !facts.any
            && !facts.stay
            && self.state != nothing
            && self.memory.searching()
            && !self.asks()
            && !self.view.rows.is_empty()
            && self.first_row().is_none()
        {
            Some(nothing)
        } else {
            None
        }
    }

    /// Does this drawing have a page that can be folded away?
    fn has_folding_page(&self) -> bool {
        self.view.has_page && (self.view.shape == Shape::Open || self.view.shape == Shape::Narrow)
    }

    /// Is there an open page that can be folded away?
    pub(super) fn page_can_fold(&self) -> bool {
        self.has_folding_page() && !self.shut
    }

    /// Folds the page away, or opens it.
    pub(super) fn fold(&mut self, shut: bool) {
        if self.has_folding_page() {
            self.memory.shut = Some(shut);
            self.shut = shut;
        }
    }

    /// Says something for a while. During a question only a refusal is said
    /// at once; the last of the rest waits until the question is answered.
    pub(super) fn say(&mut self, say: Say, tone: Tone) {
        self.say_for(say, tone, super::WORD_MS);
    }

    /// The bar is about to say something else. If it has just said that a draft
    /// was left unchanged, nobody has read that, so the panel hears of it.
    pub(super) fn unread(&mut self) {
        if let Some(l) = self.just_left.take() {
            self.tell(Effect::DraftLost(l.field));
        }
    }

    /// The message goes.
    pub(super) fn hush(&mut self) {
        self.unread();
        self.word = None;
    }

    /// The same for so many milliseconds.
    pub(super) fn say_for(&mut self, say: Say, tone: Tone, ms: u64) {
        self.unread();
        if self.asks() && tone != Tone::Why {
            self.later = Some((say, tone));
            return;
        }
        self.words = self.words.wrapping_add(1);
        self.word = Some(super::Word {
            say,
            tone,
            left: None,
            until: self.now.saturating_add(ms),
        });
    }

    /// The text the search box is drawn with.
    fn drawn_text(&self) -> crate::core::text::Text {
        match &self.view.search {
            Some(s) => copy(&s.text),
            None => Vec::new(),
        }
    }
}
