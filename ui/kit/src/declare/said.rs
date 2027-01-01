//! What is drawn with: a description that a component has made, on the element that it is of.
//!
//! No component: it holds what something is drawn with.

use std::ops::Deref;

use gpui::{
    App, Div, InteractiveElement as _, IntoElement, ParentElement as _, Stateful,
    StatefulInteractiveElement as _, Styled as _, Toggled, div,
};

use super::{Described, Kind, Reports, attach};
use crate::behind::is_behind;
use crate::drawn;
use crate::seam::{Part, Reporter};
use crate::switch::Position;

/// A description that something is drawn with. It can be read as a [`Described`].
///
/// There are two ways to one: [`Component::said`](super::Component::said), which asks the
/// `describe` of the component, and [`Described::of_a_panel`] for a panel's own picture, which
/// only the crate `frame` calls. So a `render` cannot make up what it puts on:
///
/// ```compile_fail,E0599
/// use gpui::{InteractiveElement as _, div};
/// use kit::declare::{Described, Kind};
///
/// let kind = Kind::Heading { name: "Rooms".into() };
/// Described::new(kind).put_on(div().id("rooms"), None);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Said(Described);

impl Deref for Said {
    type Target = Described;

    fn deref(&self) -> &Described {
        &self.0
    }
}

impl Said {
    /// Only for the two ways above.
    pub(super) fn new(described: Described) -> Self {
        Self(described)
    }

    /// See [`Described::part`].
    pub fn part(&self, is_it: impl Fn(&Described) -> bool) -> Self {
        Self(self.0.part(is_it))
    }

    /// See [`Described::at`].
    pub fn at(&self, part: Part) -> Self {
        Self(self.0.at(part))
    }

    /// Its parts, in their order.
    pub fn parts(&self) -> impl Iterator<Item = Self> + '_ {
        self.0.parts.iter().cloned().map(Self)
    }

    /// What lies over its line or its picture, where the hand takes hold of it. It fills
    /// what it stands in.
    pub fn track(&self, reporter: &Reporter) -> impl IntoElement + use<> {
        let track = self.part(|it| it.kind == Kind::Track);
        track.put_on(div().id("track").absolute().inset_0(), Some(reporter))
    }

    /// For a thing that is not told of and reports nothing. It changes nothing about
    /// `element`; the tests learn that it was drawn.
    pub fn put_plain<E>(&self, element: E) -> E {
        debug_assert!(
            self.kind.role().is_none() && self.reports == Reports::Nothing,
            "{self:?} goes on an element with `put_on`"
        );
        drawn::keep(&self.0, None, true, false);
        element
    }

    /// Makes `element` what this says: its role, its name and its state for assistive
    /// technology, and all that it reports to `reporter`. Components that report nothing
    /// have no reporter.
    pub fn put_on(&self, mut element: Stateful<Div>, reporter: Option<&Reporter>) -> Stateful<Div> {
        debug_assert!(
            self.reports == Reports::Nothing || reporter.is_some(),
            "{self:?} has nobody to report to"
        );
        // What lies behind a question reports nothing either: the question is in the way.
        let role = self.kind.role().filter(|_| !is_behind());
        if drawn::is_watched() {
            let id = element.interactivity().element_id.clone();
            drawn::keep(&self.0, id.as_ref(), true, role.is_some());
        }
        let toggled = |on| if on { Toggled::True } else { Toggled::False };
        let element = match role {
            Some(role) => element.role(role),
            None => element,
        };
        let element = match self.kind.name() {
            Some(name) => element.aria_label(name),
            None => element,
        };
        let element = match &self.kind {
            Kind::Button { on: Some(on), .. } => element.aria_toggled(toggled(*on)),
            Kind::Switch { position, .. } => element.aria_toggled(match position {
                Position::Off => Toggled::False,
                Position::On => Toggled::True,
                Position::Mixed | Position::Unknown => Toggled::Mixed,
            }),
            Kind::Option { chosen, .. } => element.aria_toggled(toggled(*chosen)),
            Kind::Tick { picked, .. } => element.aria_toggled(toggled(*picked)),
            Kind::Slider { value, .. }
            | Kind::Number { value, .. }
            | Kind::Address { value, .. }
            | Kind::Picture {
                value: Some(value), ..
            } => element.aria_value(value.clone()),
            Kind::Text { value, .. }
            | Kind::Field {
                words: Some(value), ..
            } => element.aria_value(value.told()),
            Kind::Tab { open, at, of, .. } => element
                .aria_selected(*open)
                .aria_position_in_set(*at)
                .aria_size_of_set(*of),
            Kind::List { count } => element.aria_size_of_set(*count),
            Kind::Row { chosen, .. } => element.aria_selected(*chosen),
            _ => element,
        };
        let element = match self.description() {
            Some(words) => element.aria_description(words),
            None => element,
        };
        let Some(reporter) = reporter else {
            return element;
        };
        match self.reports {
            Reports::Nothing => element,
            Reports::Press(part) => attach::press(reporter, element, part),
            Reports::Line(id) => element.child(attach::track(reporter, id, false)),
            Reports::Picture(id) => element.child(attach::track(reporter, id, true)),
        }
    }

    /// The same for a text that is typed. It hears the mouse by itself, because it has to
    /// know between which letters that is, and tells its owner. So what assistive technology
    /// presses goes to it too.
    pub(crate) fn put_on_text(
        &self,
        element: Stateful<Div>,
        pressed: impl Fn(&mut App) + 'static,
    ) -> Stateful<Div> {
        attach::told_press(self.put_on(element, None), move |_, cx| pressed(cx))
    }
}
