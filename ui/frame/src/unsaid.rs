//! What sleeps although its panel did not say why.
//!
//! The engine holds that something sleeps and why in two places, so a panel can leave the
//! second one empty. The frame then draws a sentence that stands in for it, and keeps
//! here that the reason is missing. Nothing in a panel may be found here: the tests of
//! the gallery and of every panel ask after each step. In a running shell it goes into
//! the log, once for each thing.

use std::cell::RefCell;
use std::collections::BTreeSet;

use kit::reason::{Fault, Reason};
use kit_core::core::ids::Label;
use kit_core::core::say::Say;
use kit_core::desk::words::{Texts, sentence};

use crate::looks::Looks;

/// So many things are remembered as logged, and no more are logged after them.
const LOGGED: usize = 64;

thread_local! {
    static UNSAID: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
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
    fn keep(&self, fault: Fault, drawn: &str) {
        let Self(kind, id, name) = self;
        // No names: they can be anybody's.
        if is_news((kind, *id)) {
            log::warn!("the {kind} {id} sleeps, and {fault}");
            let what = format!("the {kind} {name:?} sleeps, and {fault}: {drawn:?} is drawn");
            UNSAID.with_borrow_mut(|all| all.insert(what));
        }
    }

    /// Why a field sleeps. Without a reason of the panel the engine answers a press in its
    /// own words, which are drawn. The panel's are missing all the same.
    pub(crate) fn of_a_field(&self, panel: &impl Looks, why: Option<Label>) -> Reason {
        if why.is_some() {
            return self.because(panel, why);
        }
        let said = engine_says(&Say::NotAvailable(Label(0)), &[self.2]);
        self.keep(Fault::Untold, said.text());
        said
    }

    /// Why it sleeps. If the panel has no proper reason, it is kept here that there was
    /// none.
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

    /// The same reason. If it is none, that is kept here.
    pub(crate) fn given(&self, reason: Reason) -> Reason {
        if let Some(fault) = reason.fault() {
            self.keep(fault, reason.text());
        }
        reason
    }
}

/// What was drawn asleep on this thread without a proper reason, since this was asked
/// last.
pub fn unsaid() -> Vec<String> {
    KNOWN.take();
    UNSAID.take().into_iter().collect()
}

/// Fails if something was drawn asleep without a proper reason since this was asked last.
/// `place` says where.
///
/// # Panics
///
/// If there is anything.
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
    use kit::because;
    use kit::reason::Reason;
    use kit_core::core::engine::Engine;
    use kit_core::core::ids::{Label, StateId};
    use kit_core::core::input::{Act, Effect};
    use kit_core::core::view::View;
    use kit_core::desk::Host;
    use kit_core::desk::words::Texts;

    use super::{LOGGED, Sleeper, is_news, nothing_unsaid, unsaid};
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

    /// What is drawn for this reason, and what is kept of it.
    fn kept(why: impl FnOnce(&mut Words) -> Option<Label>) -> (String, Vec<String>) {
        let mut words = Words::new(Instead::new());
        let why = why(&mut words);
        let drawn = Sleeper("button", 1, "Play").because(&Panel(words), why);
        (drawn.text().to_string(), unsaid())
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
        assert!(kept[0].starts_with("the button \"Play\" sleeps, and it has no reason"));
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
        Sleeper("button", 1, "Play").because(&Panel(Words::new(Instead::new())), None);
        nothing_unsaid("the state \"off\"");
    }
}
