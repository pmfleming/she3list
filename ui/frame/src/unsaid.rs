//! What sleeps although its panel did not say why.
//!
//! The engine holds that something sleeps and why in two places, so a panel can leave the
//! second one empty. The frame then draws a sentence of the engine, because a component
//! cannot sleep without one, and keeps here that the panel's is missing. Nothing in a
//! panel may be found here: the tests of the gallery and of every panel ask after each
//! step.

use std::cell::RefCell;
use std::collections::BTreeSet;

thread_local! {
    static UNSAID: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

/// Keeps a sentence that says what sleeps, and what is wrong with its reason.
pub(crate) fn keep(says: String) {
    UNSAID.with_borrow_mut(|all| all.insert(says));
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
