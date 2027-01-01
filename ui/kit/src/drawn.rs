//! What was drawn, for tests.
//!
//! [`Said`](crate::declare::Said) writes down here what it puts on an element, whether a
//! component drew that or a panel. So a test can ask what stood on the screen, what of it
//! slept and why. Whoever knows more than is drawn, such as the commands that are hidden,
//! adds that, and also what has to be told of on the screen.
//!
//! Only a test switches it on, for its own thread. Else nothing is kept.
//!
//! No component: it holds what was drawn, for tests.

use std::cell::RefCell;

use gpui::ElementId;

use crate::behind::is_behind;
use crate::declare::Described;

/// Something that was described while a test watched.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawn {
    /// What it says of itself.
    pub said: Described,
    /// The element that it was put on. `None` if that has no id, or if it was not drawn.
    pub id: Option<ElementId>,
    /// It was put on an element, and not only added.
    pub seen: bool,
    /// Assistive technology is told of it: it is of a kind that is told of, and does not lie
    /// behind a question.
    pub told: bool,
    /// It has to be on the screen: something that is told of there has this name, and this
    /// reason if it sleeps.
    pub wanted: bool,
}

thread_local! {
    static DRAWN: RefCell<Option<Vec<Drawn>>> = const { RefCell::new(None) };
}

/// Writes down from now on what is drawn on this thread.
pub fn watch() {
    DRAWN.with_borrow_mut(|drawn| {
        drawn.get_or_insert_default();
    });
}

/// Whether anybody watches.
pub fn is_watched() -> bool {
    DRAWN.with_borrow(Option::is_some)
}

/// What was drawn since this was asked last, in its order. Nothing before [`watch`].
pub fn take() -> Vec<Drawn> {
    DRAWN.with_borrow_mut(|drawn| drawn.as_mut().map(std::mem::take).unwrap_or_default())
}

/// Adds something that is there and is not drawn.
pub fn add(said: Described) {
    keep(&said, None, false, false);
}

/// Adds something that has to be told of where this is called, by whoever draws it. What lies
/// behind a question is not told of, so it is not wanted there.
pub fn want(said: Described) {
    if !is_behind() {
        push(Drawn {
            said,
            id: None,
            seen: false,
            told: false,
            wanted: true,
        });
    }
}

pub(crate) fn keep(said: &Described, id: Option<&ElementId>, seen: bool, told: bool) {
    push(Drawn {
        said: said.clone(),
        id: id.cloned(),
        seen,
        told,
        wanted: false,
    });
}

fn push(it: Drawn) {
    DRAWN.with_borrow_mut(|drawn| {
        if let Some(drawn) = drawn {
            drawn.push(it);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{add, is_watched, take, watch};
    use crate::declare::{Described, Kind};

    #[test]
    fn nothing_is_kept_until_a_test_watches() {
        add(Described::new(Kind::Ornament));
        assert!(!is_watched() && take().is_empty());
        watch();
        add(Described::new(Kind::Ornament));
        assert_eq!(take().len(), 1);
        assert!(is_watched() && take().is_empty());
    }
}
