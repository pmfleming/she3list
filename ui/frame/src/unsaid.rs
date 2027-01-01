//! What sleeps although its panel did not say why.
//!
//! The engine holds that something sleeps and why in two places, so a panel can leave the
//! second one empty. The frame then draws a sentence that stands in for it, and the reason
//! says of itself that it is missing. Nothing in a panel may have such a reason: the tests of
//! the gallery and of every panel ask after each step, with [`nothing_unsaid`]. They learn
//! it from [`kit::drawn`], where everything is that was drawn, and with it all that the
//! engine knows of and that is not seen. In a running shell it goes into the log, once for
//! each thing.

#![expect(
    clippy::disallowed_methods,
    reason = "the engine speaks here, and what stands in for a reason is made here"
)]

use std::cell::RefCell;
use std::collections::BTreeSet;

use gpui::SharedString;
use kit::button::Button;
use kit::declare::{Component as _, Described, Kind, Typed};
use kit::drawn::{self, Drawn};
use kit::reason::{Fault, MOST, Origin, Reason};
use kit_core::core::field::Control;
use kit_core::core::ids::Label;
use kit_core::core::say::Say;
use kit_core::desk::words::{Texts, sentence};

use crate::looks::Looks;
use crate::view::PanelView;

/// So many things are remembered as logged, and no more are logged after them.
const LOGGED: usize = 64;

thread_local! {
    static KNOWN: RefCell<BTreeSet<(&'static str, u32)>> = const { RefCell::new(BTreeSet::new()) };
}

/// Whether this thing was not in the log yet. Remembers it, as long as there is room.
fn is_news(thing: (&'static str, u32)) -> bool {
    KNOWN.with_borrow_mut(|known| known.len() < LOGGED && known.insert(thing))
}

/// Everything is called `{}`, so that a sentence comes out with its places.
struct Places;

impl Texts for Places {
    fn text(&self, _: Label) -> String {
        "{}".into()
    }

    fn title(&self) -> String {
        "{}".into()
    }
}

/// A sentence of the engine about `names` as a reason.
pub(crate) fn engine_says(say: &Say, names: &[&str]) -> Reason {
    Reason::of_the_engine(&sentence(&Places, say), names)
}

/// What sleeps: which component it is drawn as, its number there, and its name.
pub(crate) struct Sleeper<'a>(pub &'static str, pub u32, pub &'a str);

impl Sleeper<'_> {
    fn log(&self, fault: Fault) {
        let Self(kind, id, _) = self;
        // No names: they can be anybody's.
        if is_news((kind, *id)) {
            log::warn!("the {kind} {id} sleeps, and {fault}");
        }
    }

    /// Why a field sleeps. Without a reason of the panel the engine answers a press in its
    /// own words, which are drawn.
    pub(crate) fn of_a_field(&self, panel: &impl Looks, why: Option<Label>) -> Reason {
        if why.is_some() {
            return self.because(panel, why);
        }
        let said = engine_says(&Say::NotAvailable(Label(0)), &[self.2]);
        self.log(Fault::Untold);
        said
    }

    /// Why it sleeps. If the panel has no proper reason, that is logged.
    pub(crate) fn because(&self, panel: &impl Looks, why: Option<Label>) -> Reason {
        let given = match why {
            None => {
                let stand_in = engine_says(&Say::NotAvailable(Label(0)), &[self.2]);
                Reason::missing(stand_in.text().clone(), Fault::Untold)
            }
            Some(why) => (panel.reason(why))
                .unwrap_or_else(|| Reason::missing(panel.text(why), Fault::Plain)),
        };
        self.given(given)
    }

    /// The same reason. If it is none, that is logged.
    pub(crate) fn given(&self, reason: Reason) -> Reason {
        if let Some(fault) = reason.fault() {
            self.log(fault);
        }
        reason
    }
}

impl<P: Looks> PanelView<P> {
    /// Tells the tests of all that the engine has here, whether it is seen or not: a command
    /// that is hidden, or a field under a tab that is not open, needs a reason as well.
    pub(crate) fn tell_all(&self) {
        let view = self.engine.view();
        let add = |kind, asleep| drawn::add(Described::new(kind).asleep(asleep));
        for command in self.commands() {
            drawn::add(Button::said(&self.button(command)));
        }
        for field in &view.fields {
            let name = self.words(field.name);
            add(Kind::Field { name, words: None }, self.why_off(field));
            let Control::Pick { options, .. } = &field.control else {
                continue;
            };
            for option in options {
                let kind = Kind::Option {
                    name: self.words(option.name),
                    chosen: false,
                };
                add(kind, self.why_no_option(field.id, option));
            }
        }
        for tab in &view.tabs {
            let kind = Kind::Tab {
                name: self.words(tab.name),
                open: false,
                at: 0,
                of: 0,
            };
            add(kind, self.why_no_tab(tab));
        }
        let search = Kind::Text {
            name: self.panel.search_hint(),
            value: Typed::Text(SharedString::default()),
        };
        add(search, self.why_no_search());
        if let Some(question) = view.question {
            let firm = question.firm;
            let sleeper = ("question", 0, question.says);
            let text = self.words(question.says);
            add(
                Kind::Question { text },
                self.asleep(sleeper, firm.is_some(), firm),
            );
        }
    }
}

/// Writes down from now on what panels draw on this thread, and what they have beside it. A
/// test calls it before it opens a panel.
pub fn watch() {
    drawn::watch();
}

/// What is wrong with the reason of something that sleeps, if anything is.
fn fault(drawn: &Drawn) -> Option<String> {
    let said = &drawn.said;
    let why = said.asleep.as_ref()?;
    let fault = match why.origin() {
        Origin::Missing(fault) => fault,
        Origin::Given if why.words() > MOST => Fault::Long(why.words()),
        Origin::Given => return None,
        // The engine has a sentence of its own only for the button that looks again. What it
        // says of a field tells nobody why.
        Origin::Engine if matches!(said.kind, Kind::Button { .. }) => return None,
        Origin::Engine => Fault::Untold,
    };
    let name = said.name().unwrap_or_default();
    let text = why.text();
    Some(format!("{name:?} sleeps, and {fault}: {text:?} is said"))
}

/// What sleeps without a proper reason, of all that was drawn on this thread, or was there,
/// since this was asked last.
///
/// # Panics
///
/// If nobody called [`watch`].
pub fn unsaid() -> Vec<String> {
    assert!(
        drawn::is_watched(),
        "nobody watches: call `frame::unsaid::watch()` before the panel is opened"
    );
    KNOWN.take();
    let all: BTreeSet<String> = drawn::take().iter().filter_map(fault).collect();
    all.into_iter().collect()
}

/// Fails if something sleeps without a proper reason, or did so since this was asked last.
/// `place` says where.
///
/// # Panics
///
/// If there is anything, and if nobody called [`watch`].
#[track_caller]
pub fn nothing_unsaid(place: &str) {
    let unsaid = unsaid();
    assert!(
        unsaid.is_empty(),
        "{place}: what sleeps says why, in a sentence of its panel. Make it with \
         `words.why(because!(\"…\"))` and give it where the panel declares the thing, \
         as `why` or with `.asleep(…)` or `.off(…)`:\n{}",
        unsaid.join("\n")
    );
}

#[cfg(test)]
mod tests {
    use kit::Sign;
    use kit::because;
    use kit::button::{Button, ButtonData};
    use kit::declare::{Component as _, Described};
    use kit::drawn::add;
    use kit::reason::{Fault, Reason};
    use kit_core::core::engine::Engine;
    use kit_core::core::ids::{Label, StateId};
    use kit_core::core::input::{Act, Effect};
    use kit_core::core::view::View;
    use kit_core::desk::Host;
    use kit_core::desk::words::Texts;

    use super::{LOGGED, Sleeper, is_news, nothing_unsaid, unsaid, watch};
    use crate::looks::Looks;
    use crate::words::{Instead, Words};

    /// A panel that has only words.
    struct Panel(Words);

    impl Texts for Panel {
        fn text(&self, label: Label) -> String {
            self.0.text(label)
        }
        fn title(&self) -> String {
            String::new()
        }
    }

    impl Host for Panel {
        fn draw(&mut self, _: StateId) -> View {
            unreachable!("nothing is drawn here")
        }
        fn hear(&mut self, _: &Engine, _: &Effect) -> Vec<Act> {
            Vec::new()
        }
    }

    impl Looks for Panel {
        fn reason(&self, why: Label) -> Option<Reason> {
            self.0.reason(why)
        }
    }

    fn button(why: Reason) -> Described {
        Button::said(&ButtonData {
            asleep: Some(why),
            ..ButtonData::new(1, Sign::Play, "Play")
        })
    }

    /// What is drawn for this reason, and what is found of it.
    fn kept(why: impl FnOnce(&mut Words) -> Option<Label>) -> (String, Vec<String>) {
        let mut words = Words::new(Instead::new());
        let why = why(&mut words);
        let drawn = Sleeper("button", 1, "Play").because(&Panel(words), why);
        let text = drawn.text().to_string();
        watch();
        add(button(drawn));
        (text, unsaid())
    }

    #[test]
    fn a_proper_reason_is_drawn_and_nothing_is_kept() {
        let (drawn, kept) = kept(|words| Some(words.why_of(because!("{} plays"), [&"Moss"])));
        assert_eq!((&drawn[..], kept.len()), ("Moss plays", 0));
        nothing_unsaid("here");
    }

    #[test]
    fn what_has_no_reason_is_found() {
        let (drawn, kept) = kept(|_| None);
        assert_eq!(drawn, "Play is not available");
        assert!(kept[0].starts_with("\"Play\" sleeps, and it has no reason"));
    }

    #[test]
    fn a_reason_that_nobody_counted_is_found() {
        let (drawn, kept) = kept(|words| Some(words.label("Not now")));
        assert_eq!(drawn, "Not now");
        assert!(kept[0].contains("not made with `because!`"), "{kept:?}");
    }

    /// Two short sentences can be a long one together.
    #[test]
    fn a_reason_of_two_sentences_is_counted_whole() {
        let (_, kept) = kept(|words| {
            let inner = words.because(because!("{} cannot be started from here"), [&"Moss"]);
            Some(words.keep_reason(inner.within(because!("Wait a while: {}"))))
        });
        assert!(kept[0].contains("has 9 words"), "{kept:?}");
    }

    /// Whatever a panel forgets, and however often it is drawn.
    #[test]
    fn what_is_logged_takes_no_more_room_than_it_may() {
        watch();
        unsaid();
        let news = (0..1000)
            .chain(0..1000)
            .filter(|id| is_news(("button", *id)));
        assert_eq!(news.count(), LOGGED);
        unsaid();
    }

    #[test]
    #[should_panic(expected = "the state \"off\": what sleeps says why")]
    fn what_is_kept_fails_a_test() {
        watch();
        add(button(Reason::missing("Not now", Fault::Untold)));
        nothing_unsaid("the state \"off\"");
    }

    /// Else a test that forgot it would never fail.
    #[test]
    #[should_panic(expected = "nobody watches")]
    fn a_test_has_to_watch_before_it_asks() {
        nothing_unsaid("here");
    }
}
