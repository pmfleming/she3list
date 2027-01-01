//! What sleeps although its panel did not say why.
//!
//! The engine holds that something sleeps and why in two places, so a panel can leave the
//! second one empty. The frame then draws a sentence of the engine, because a component
//! cannot sleep without one, and keeps here that the panel's is missing. Nothing in a
//! panel may be found here: the tests of the gallery and of every panel ask after each
//! step.

use std::cell::RefCell;
use std::collections::BTreeSet;

use kit::reason::{self, Reason};
use kit_core::core::ids::Label;
use kit_core::core::say::Say;
use kit_core::desk::words::{Texts, sentence};

use crate::looks::Looks;

thread_local! {
    static UNSAID: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

/// Everything is called the same. With `{}` the words of a sentence can be counted
/// without the names in it.
struct Called<'a>(&'a str);

impl Texts for Called<'_> {
    fn text(&self, _: Label) -> String {
        self.0.into()
    }

    fn title(&self) -> String {
        self.0.into()
    }
}

/// A sentence of the engine as a reason.
pub(crate) fn engine_says(texts: &impl Texts, say: &Say) -> Reason {
    let words = reason::words(&sentence(&Called("{}"), say));
    Reason::counted(sentence(texts, say), words)
}

/// What sleeps: which component it is drawn as, and its name.
pub(crate) struct Sleeper<'a>(pub &'a str, pub &'a str);

impl Sleeper<'_> {
    fn keep(&self, what: &str) {
        let Self(kind, name) = self;
        UNSAID.with_borrow_mut(|all| all.insert(format!("the {kind} {name:?} sleeps {what}")));
    }

    /// Why it sleeps. If the panel has no proper reason, it is kept here that there was
    /// none.
    pub(crate) fn because(&self, panel: &impl Looks, why: Option<Label>) -> Reason {
        let Some(why) = why else {
            self.keep("without a reason");
            return engine_says(&Called(self.1), &Say::NotAvailable(Label(0)));
        };
        if let Some(reason) = panel.reason(why) {
            return self.counted(reason);
        }
        let text = panel.text(why);
        self.keep(&format!(
            "because {text:?}, which was not made with `Words::why`"
        ));
        let words = reason::words(&text);
        Reason::counted(text, words)
    }

    /// The same reason. If it is too long, that is kept here.
    pub(crate) fn counted(&self, reason: Reason) -> Reason {
        let (text, count, most) = (reason.text(), reason.words(), reason::MOST);
        if count > most {
            self.keep(&format!(
                "because {text:?}, which has {count} words and may have {most}"
            ));
        }
        reason
    }
}

/// What was drawn asleep on this thread without a proper reason, since this was asked
/// last.
pub fn unsaid() -> Vec<String> {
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

    use super::{Sleeper, nothing_unsaid, unsaid};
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
        let drawn = Sleeper("button", "Play").because(&Panel(words), why);
        (drawn.to_string(), unsaid())
    }

    #[test]
    fn a_proper_reason_is_drawn_and_nothing_is_kept() {
        let (drawn, kept) = kept(|words| Some(words.why_of(because!("{} plays"), &["Moss"])));
        assert_eq!((&drawn[..], kept.len()), ("Moss plays", 0));
        nothing_unsaid("here");
    }

    #[test]
    fn what_has_no_reason_is_found() {
        let (drawn, kept) = kept(|_| None);
        assert_eq!(drawn, "Play is not available");
        assert_eq!(kept, ["the button \"Play\" sleeps without a reason"]);
    }

    #[test]
    fn a_reason_that_nobody_counted_is_found() {
        let (drawn, kept) = kept(|words| Some(words.label("Not now")));
        assert_eq!(drawn, "Not now");
        assert!(kept[0].contains("not made with `Words::why`"), "{kept:?}");
    }

    /// Two short sentences can be a long one together.
    #[test]
    fn a_reason_of_two_sentences_is_counted_whole() {
        let (_, kept) = kept(|words| {
            let inner = words.because(because!("{} cannot be started from here"), &["Moss"]);
            Some(words.keep_reason(inner.within(because!("Wait a while: {}"))))
        });
        assert!(kept[0].contains("has 9 words"), "{kept:?}");
    }

    #[test]
    #[should_panic(expected = "the state \"off\": what sleeps says why")]
    fn what_is_kept_fails_a_test() {
        Sleeper("button", "Play").because(&Panel(Words::new(Instead::new())), None);
        nothing_unsaid("the state \"off\"");
    }
}
