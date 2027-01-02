//! What the status bar says now, and what else is told at a glance.

use super::{Engine, Focus, Label, Say, Tone};
use crate::core::field::{Control, End, Field, Layout, Zone};
use crate::core::find::{has_words, under};
use crate::core::ids::TabId;
use crate::core::say::{EnterDoes, Hint, Line, Offer, Source, Spoken, spoken};
use crate::core::view::Place;
use tv_contract::contract;

/// How F5 looks.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone, Copy))]
pub struct LookNow {
    /// It cannot be used now.
    pub asleep: bool,
    /// It turns: the service is busy.
    pub turning: bool,
    /// What is shown is old.
    pub old: bool,
}

/// How a heading looks.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone, Copy))]
pub struct Heading {
    /// It is not shown.
    pub hidden: bool,
    /// The number beside it; `None` for the panel's own number.
    pub number: Option<usize>,
}

/// A sentence with its source and colour.
type Spoke = (Source, Say, Tone);

impl Engine {
    /// The status bar at this moment.
    #[contract(
        id = "kit.bar.refusal_first",
        promise = "Why something was refused is said before everything else. Only a question, which first names a wrong value, and a countdown keep the bar.",
        statement = r#"
            ∀ (e : core.engine.Engine) (l : core.say.Line) (w : core.say.Word), e.word = some w → w.tone = .Why →
              ¬ Asking e → core.engine.speak.Engine.is_counting_aloud e = ok false →
                core.engine.speak.Engine.line e = ok l → l.source = .Refusal ∧ l.say = w.say
        "#,
        definitions = "specs/engine.lean",
        tier = T4,
    )]
    #[contract(
        id = "kit.bar.order",
        promise = "Outside questions, countdowns and bars that hold, the bar says the first of these that there is: why something was refused, a wrong value, a failed save, a save on its way, news, what the pointer is on, the marked field, the sentence at rest.",
        statement = r#"
            ∀ (e : core.engine.Engine) (l : core.say.Line), ¬ Asking e →
              core.engine.speak.Engine.is_counting_aloud e = ok false → e.view.bar.holds = false →
                core.engine.speak.Engine.line e = ok l →
                  FirstToSpeak (Sentences e) (l.source, l.say, l.tone) ∨
                  ((∀ x ∈ Sentences e, x = ok none) ∧ core.engine.speak.Engine.at_rest e = ok (l.source, l.say, l.tone))
        "#,
        definitions = "specs/engine.lean",
        tier = T4,
    )]
    pub fn line(&self) -> Line {
        let (source, say, tone) = self.said_now();
        Line {
            offer: self.offer_beside(source),
            source,
            say,
            tone,
            service: self.laid.is_some(),
            hints: self.hints(),
        }
    }

    /// The sentence with its source and colour.
    fn said_now(&self) -> Spoke {
        match self.spoke() {
            Some(said) => said,
            None => self.at_rest(),
        }
    }

    /// The way out of a failed save, unless a wrong value is spoken of.
    fn offer_beside(&self, source: Source) -> Option<Offer> {
        if source == Source::Invalid || !self.shows_offer() {
            return None;
        }
        self.offer()
    }

    /// The sentence at rest: the service's, if it lies over this one.
    fn at_rest(&self) -> Spoke {
        let bar = self.view.bar;
        match self.laid {
            Some(s) if bar.at_rest || self.lent => (Source::Rest, Say::Own(s.says), s.tone),
            Some(s) => (Source::Rest, Say::Own(bar.says), s.tone),
            None => (Source::Rest, Say::Own(bar.says), bar.tone),
        }
    }

    /// Does a countdown have the bar? Then almost nothing else may speak.
    fn is_counting_aloud(&self) -> bool {
        let in_bar = match self.view.countdown {
            Some(c) => c.in_bar,
            None => false,
        };
        self.view.bar.tone == Tone::Warn
            && self.laid.is_none()
            && (in_bar || (!self.asks() && self.view.bar.told))
    }

    /// The message that stands for a while.
    fn news(&self) -> Option<Spoke> {
        match &self.word {
            Some(w) if w.tone == Tone::Why => Some((Source::Refusal, w.say.clone(), Tone::Why)),
            Some(w) => Some((Source::News, w.say.clone(), w.tone)),
            None => None,
        }
    }

    /// The message, if it tells why something was refused.
    fn refusal(&self) -> Option<Spoke> {
        match self.news() {
            Some((Source::Refusal, say, tone)) => Some((Source::Refusal, say, tone)),
            _ => None,
        }
    }

    /// The field that has the marker.
    pub fn marked(&self) -> Option<&Field> {
        match (self.focus, self.field) {
            (Focus::Field, Some(i)) => self.view.fields.get(i),
            _ => None,
        }
    }

    /// The value of the marked field is wrong.
    fn says_invalid(&self) -> Option<Spoke> {
        match self.marked() {
            Some(f) if f.is_invalid() => Some((
                Source::Invalid,
                match f.rule {
                    Some(rule) => Say::Own(rule),
                    None => Say::NotValid(f.name),
                },
                Tone::Err,
            )),
            _ => None,
        }
    }

    /// The first save that is on its way.
    fn says_saving(&self) -> Option<Spoke> {
        match self.first_saving() {
            Some(n) => Some((Source::Saving, Say::Saving(n), Tone::Busy)),
            None => None,
        }
    }

    /// The first save that failed.
    fn says_failed(&self) -> Option<Spoke> {
        let Some(i) = self.failed_field() else {
            return None;
        };
        match self.view.fields.get(i) {
            Some(f) => Some((
                Source::Failure,
                match f.failure() {
                    Some(l) => Say::Own(l),
                    None => Say::NotSaved(f.name),
                },
                Tone::Err,
            )),
            None => None,
        }
    }

    /// The choice that is being made.
    fn says_choice(&self) -> Option<Spoke> {
        match self.marked() {
            Some(f) if self.edit.is_some() && matches!(f.control, Control::Pick { .. }) => {
                match spoken(f) {
                    Spoken::Nothing => None,
                    value => Some((
                        Source::Field,
                        Say::Choosing {
                            name: f.name,
                            value,
                        },
                        Tone::Plain,
                    )),
                }
            }
            _ => None,
        }
    }

    /// The mark of a pair that is edited.
    fn says_end(&self) -> Option<Spoke> {
        let Some(f) = self.marked() else {
            return None;
        };
        if self.edit.is_none() {
            return None;
        }
        match &f.control {
            Control::Pair {
                lower,
                upper,
                editing,
                ..
            } => Some((
                Source::Field,
                Say::EditingEnd {
                    end: *editing,
                    value: match editing {
                        End::Lower => *lower,
                        End::Upper => *upper,
                    },
                    wording: f.wording,
                },
                Tone::Plain,
            )),
            _ => None,
        }
    }

    /// What the bar says instead of the sentence at rest.
    fn spoke(&self) -> Option<Spoke> {
        if self.asks() {
            return self.spoke_in_question();
        }
        if self.is_counting_aloud() {
            return if self.view.bar.told {
                self.refusal()
            } else {
                None
            };
        }
        let mut said = self.refusal();
        if said.is_none() {
            said = self.says_invalid();
        }
        if said.is_none() {
            said = self.says_failed();
        }
        if said.is_none() {
            said = self.says_saving();
        }
        if said.is_none() {
            said = self.news();
        }
        if said.is_none() {
            said = self.says_pointed();
        }
        if said.is_none() && !self.view.bar.holds {
            said = self.says_field();
        }
        if self.view.bar.holds && self.view.bar.runs {
            // Something is running; nothing saved before covers it.
            return match said {
                Some((Source::Refusal | Source::Invalid | Source::Pointed, _, _)) => said,
                Some(_) => self.says_pointed(),
                None => None,
            };
        }
        said
    }

    /// What the pointer is on.
    fn says_pointed(&self) -> Option<Spoke> {
        match &self.pointed {
            Some((say, tone)) => Some((Source::Pointed, say.clone(), *tone)),
            None => None,
        }
    }

    /// The field that has the marker.
    fn says_field(&self) -> Option<Spoke> {
        let mut said = self.says_end();
        if said.is_none() {
            said = self.says_choice();
        }
        if said.is_none() {
            if let Some(f) = self.marked() {
                said = Some((
                    Source::Field,
                    Say::Own(f.help.unwrap_or(f.name)),
                    Tone::Plain,
                ));
            }
        }
        said
    }

    /// The bar while a question is open.
    fn spoke_in_question(&self) -> Option<Spoke> {
        if self.is_counting_aloud() {
            return self.refusal();
        }
        let invalid = self.says_invalid();
        if invalid.is_some() {
            return invalid;
        }
        let refusal = self.refusal();
        if refusal.is_some() {
            return refusal;
        }
        if let Some(f) = self.marked() {
            if f.control.is_switch() {
                let say = match f.help {
                    Some(help) if f.tells => Say::Own(help),
                    _ => Say::Flips {
                        name: f.name,
                        value: spoken(f),
                    },
                };
                return Some((Source::Field, say, Tone::Plain));
            }
            let untouched = f.first && !self.is_changed();
            if !untouched {
                let choice = self.says_choice();
                if choice.is_some() {
                    return choice;
                }
                if let Some(help) = f.help {
                    return Some((Source::Field, Say::Own(help), Tone::Plain));
                }
            }
        }
        match self.view.question {
            Some(q) => Some((Source::Question, Say::Own(q.says), Tone::Plain)),
            None => None,
        }
    }

    /// Is there a failed save, and room for the way out of it?
    fn shows_offer(&self) -> bool {
        !self.view.bar.own_keys && !self.asks() && self.failed_field().is_some()
    }

    /// Do the keys for "again" and "drop" work now?
    pub(super) fn offers_retry(&self) -> bool {
        self.shows_offer()
            && match self.spoke() {
                Some((Source::Invalid, _, _)) => false,
                _ => true,
            }
    }

    /// The way out of the first failed save.
    fn offer(&self) -> Option<Offer> {
        let Some(i) = self.failed_field() else {
            return None;
        };
        match self.view.fields.get(i) {
            Some(f) => match &f.failed {
                Some(failed) if failed.theirs.is_some() => Some(Offer::YoursOrTheirs),
                Some(_) => Some(Offer::RetryOrDrop),
                None => None,
            },
            None => None,
        }
    }

    /// Is the act of the open question asleep?
    fn act_sleeps(&self) -> bool {
        let mut i = 0;
        while i < self.view.commands.len() {
            if let Some(c) = self.view.commands.get(i) {
                if c.place == Place::Question && c.primary && c.asleep {
                    return true;
                }
            }
            i = i.saturating_add(1);
        }
        false
    }

    /// The keys that work on the marked field.
    fn hints(&self) -> Vec<Hint> {
        let mut out = Vec::new();
        let Some(f) = self.marked() else {
            return out;
        };
        let editing = self.edit.is_some();
        if f.off && !editing {
            return out;
        }
        let (up_down, left_right) = arrows(&f.control);
        if f.looks {
            if let Control::Own {
                up_down,
                left_right,
                ..
            } = &f.control
            {
                if *up_down {
                    out.push(Hint::UpDown);
                }
                if *left_right {
                    out.push(Hint::LeftRight);
                }
            }
            out.push(Hint::TabNext);
            return out;
        }
        let asks = self.asks();
        if editing {
            if up_down {
                out.push(Hint::UpDown);
            }
            if left_right {
                out.push(Hint::LeftRight);
            }
            if !asks || !self.act_sleeps() {
                out.push(Hint::Enter(match f.does {
                    Some(l) => EnterDoes::Own(l),
                    None => EnterDoes::Saves,
                }));
            }
            if !asks {
                out.push(Hint::EscDrops);
            }
            return out;
        }
        if f.control.is_switch() {
            out.push(if asks {
                Hint::SpaceFlips
            } else {
                Hint::Enter(EnterDoes::Flips)
            });
        } else {
            out.push(Hint::Enter(EnterDoes::Edits));
        }
        out.push(Hint::TabNext);
        out
    }

    /// Does this tab tell that something on it is invalid or failed?
    pub fn tab_tells(&self, tab: TabId) -> bool {
        if let Some(i) = self.view.tab_place(tab) {
            if let Some(t) = self.view.tabs.get(i) {
                if t.tells {
                    return false;
                }
            }
        }
        let mut i = 0;
        while i < self.view.fields.len() {
            if let Some(f) = self.view.fields.get(i) {
                if f.zone == Zone::Tab(tab) && (f.failed.is_some() || f.is_invalid()) {
                    return true;
                }
            }
            i = i.saturating_add(1);
        }
        false
    }

    /// F5 as it stands now.
    pub fn look(&self) -> LookNow {
        LookNow {
            asleep: self.view.bar.look.asleep,
            turning: match self.laid {
                Some(s) => s.tone == Tone::Busy,
                None => self.view.bar.tone == Tone::Busy,
            },
            old: match self.laid {
                Some(s) => matches!(s.tone, Tone::Warn | Tone::Err),
                None => false,
            },
        }
    }

    /// How many rows are shown, helper rows among them.
    pub fn shown_rows(&self) -> usize {
        let mut shown: usize = 0;
        let mut i = 0;
        while i < self.view.rows.len() {
            if let Some(r) = self.view.rows.get(i) {
                if !r.hidden {
                    shown = shown.saturating_add(1);
                }
            }
            i = i.saturating_add(1);
        }
        shown
    }

    /// Is the list looked through for words now?
    fn looks_for_words(&self) -> bool {
        !self.memory.rest && has_words(&self.memory.query)
    }

    /// "3 of 12": the first number, if the bar should count that way. `total`
    /// is the panel's own number of things.
    pub fn counted(&self, total: usize) -> Option<usize> {
        let shown = self.shown_rows();
        if self.looks_for_words()
            || self.memory.only.is_some()
            || (self.panel.hides && shown != total)
        {
            Some(shown)
        } else {
            None
        }
    }

    /// How a heading stands over what is shown. `keep` is for one that stays
    /// also when nothing is under it.
    pub fn heading(&self, heading: u32, keep: bool) -> Heading {
        // A drawing without rows keeps its headings as they are drawn.
        if self.view.rows.is_empty() {
            return Heading {
                hidden: false,
                number: None,
            };
        }
        let (things, helpers) = under(&self.view.rows, heading);
        let looks = self.looks_for_words();
        Heading {
            hidden: (things == 0 && helpers == 0 && !keep) || (self.panel.ranked && looks),
            number: if looks || self.memory.only.is_some() || self.panel.hides {
                Some(things)
            } else {
                None
            },
        }
    }

    /// The name of the field at the marker, for the bar.
    pub fn marked_name(&self) -> Option<Label> {
        match self.marked() {
            Some(f) => Some(f.name),
            None => None,
        }
    }

    /// The name of the first field whose save is on its way.
    fn first_saving(&self) -> Option<Label> {
        if let Some(b) = self.memory.busy.get(0) {
            return Some(b.name);
        }
        let mut i = 0;
        while i < self.view.fields.len() {
            if let Some(f) = self.view.fields.get(i) {
                if f.saving {
                    return Some(f.name);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }
}

/// Which arrows an open field answers to, as the bar shows them.
fn arrows(control: &Control) -> (bool, bool) {
    match control {
        Control::Words { .. } => (false, false),
        Control::Pick {
            options, layout, ..
        } => match layout {
            Layout::Reel => (true, false),
            Layout::Line => (false, true),
            Layout::Grid(n) => ((*n as usize) < options.len(), true),
        },
        Control::Own {
            up_down,
            left_right,
            ..
        } => {
            if *up_down || *left_right {
                (*up_down, *left_right)
            } else {
                (false, true)
            }
        }
        Control::Pair { .. } | Control::Address { .. } => (true, true),
        Control::Switch { .. } | Control::Slider { .. } | Control::Number { .. } => (false, true),
    }
}
