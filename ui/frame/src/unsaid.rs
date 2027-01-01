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

/// Why the thing of this name sleeps. If the panel has no proper reason, it is kept here
/// that there was none.
pub(crate) fn because(panel: &impl Looks, why: Option<Label>, name: &str) -> Reason {
    let keep = |what: String| {
        UNSAID.with_borrow_mut(|all| all.insert(format!("{name:?} sleeps {what}")));
    };
    let Some(why) = why else {
        keep("without a reason".into());
        return engine_says(&Called(name), &Say::NotAvailable(Label(0)));
    };
    let Some(reason) = panel.reason(why) else {
        let text = panel.text(why);
        keep(format!(
            "because {text:?}, which was not made with `Words::why`"
        ));
        let words = reason::words(&text);
        return Reason::counted(text, words);
    };
    if reason.words() > reason::MOST {
        let (text, count, most) = (reason.text(), reason.words(), reason::MOST);
        keep(format!(
            "because {text:?}, which has {count} words and may have {most}"
        ));
    }
    reason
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
