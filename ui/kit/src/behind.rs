//! What lies behind a question.
//!
//! It is still seen, and nothing of it can be pressed. So assistive technology is told of
//! the question and of the status line, and not of what is behind them: else it would offer
//! what does not answer, and often the same words twice.
//!
//! No component: it holds what lies behind a question. `Behind` is drawn by `Frame`.

use std::cell::Cell;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Window,
};

thread_local! {
    static BEHIND: Cell<bool> = const { Cell::new(false) };
}

/// Whether what is made now lies behind a question.
pub(crate) fn is_behind() -> bool {
    BEHIND.get()
}

/// Draws an element as it is. Whatever is made inside of it is not told of.
pub(crate) struct Behind(AnyElement);

impl Behind {
    pub(crate) fn new(element: impl IntoElement) -> Self {
        Self(element.into_any_element())
    }

    /// Components make their elements only while they are laid out, and some later still.
    fn within<T>(&mut self, step: impl FnOnce(&mut AnyElement) -> T) -> T {
        let before = BEHIND.replace(true);
        let done = step(&mut self.0);
        BEHIND.set(before);
        done
    }
}

impl Element for Behind {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.within(|it| it.request_layout(window, cx)), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.within(|it| it.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.within(|it| it.paint(window, cx));
    }
}
