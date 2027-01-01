//! A picture that a panel draws by itself.
//!
//! What a panel draws without a component of the kit comes to the frame as a [`Pictured`]:
//! with what it says of itself. The frame puts that on it, so that assistive technology is
//! told of it and the hand reaches it, and the tests see whether every field that is on the
//! screen is told of, see [`crate::unsaid`].

#![expect(
    clippy::disallowed_methods,
    reason = "what a panel says of its own picture is put on here, and nowhere else"
)]

use std::ops::Deref;

use gpui::{
    AnyElement, App, Bounds, Div, InteractiveElement as _, IntoElement, Pixels, RenderOnce,
    SharedString, Window,
};
use kit::declare::{Component, Described, Kind, Said};
use kit::seam::Reporter;

/// A picture of a panel, and what it says of itself.
///
/// It says so when it is drawn. Give back one that is made, and not one that was asked for
/// and dropped.
#[derive(IntoElement)]
#[must_use]
pub struct Pictured(What);

type Draw = dyn FnOnce(&Own, &mut Window, &mut App) -> Div;

enum What {
    Nothing,
    /// It says it by itself.
    Told(AnyElement),
    Own {
        described: Box<Described>,
        reporter: Option<Reporter>,
        draw: Box<Draw>,
    },
}

impl Pictured {
    /// Something the panel draws by itself. `described` says all of it: what it is, its name,
    /// its value, why its field does not apply now, and what it reports. A picture that reports
    /// something has a `reporter`.
    ///
    /// `draw` makes the picture, without an id: that is for the frame to give. It is given what
    /// the picture says, and where the hand can take hold of it: [`Own::track`].
    pub fn new(
        described: Described,
        reporter: Option<&Reporter>,
        draw: impl FnOnce(&Own, &mut Window, &mut App) -> Div + 'static,
    ) -> Self {
        Self(What::Own {
            described: Box::new(described),
            reporter: reporter.cloned(),
            draw: Box::new(draw),
        })
    }

    /// A component. It says of itself what it is.
    pub fn component(component: impl Component + IntoElement) -> Self {
        Self(What::Told(component.into_any_element()))
    }

    /// Several pictures in one. What is around them says nothing itself.
    pub fn several(
        pictures: impl IntoIterator<Item = Self>,
        around: impl FnOnce(Vec<AnyElement>) -> Div,
    ) -> Self {
        let pictures = pictures.into_iter().map(Self::into_any_element).collect();
        Self(What::Told(around(pictures).into_any_element()))
    }

    /// There is nothing to see. A field that is on the screen cannot be drawn so: a test that
    /// asks [`nothing_unsaid`](crate::unsaid::nothing_unsaid) fails.
    pub fn nothing() -> Self {
        Self(What::Nothing)
    }

    /// The same picture with something around it that only gives it its place.
    pub fn within(self, around: impl FnOnce(AnyElement) -> Div) -> Self {
        Self(What::Told(
            around(self.into_any_element()).into_any_element(),
        ))
    }
}

/// What a picture of the panel's own says, while it is drawn.
pub struct Own {
    said: Said,
    reporter: Option<Reporter>,
}

impl Deref for Own {
    type Target = Said;

    fn deref(&self) -> &Said {
        &self.said
    }
}

impl Own {
    /// What lies over all that it stands in, where the hand takes hold of the picture. It is
    /// for what was described [`with_picture`](Described::with_picture). Nothing if nobody
    /// hears of the hand.
    pub fn track(&self) -> Option<impl IntoElement + use<>> {
        Some(self.said.track(self.reporter.as_ref()?))
    }

    /// The same only at these places of what it stands in, for what was described
    /// [`with_places`](Described::with_places). They can come from an
    /// [`Area`](kit::chart::Area).
    pub fn track_in(
        &self,
        places: impl IntoIterator<Item = impl Into<Bounds<Pixels>>>,
    ) -> Option<AnyElement> {
        let places = places.into_iter().map(Into::into);
        Some(self.said.track_in(self.reporter.as_ref()?, places))
    }

    /// The things that were described [`with_things`](Described::with_things), each at its
    /// place of what this stands in. Lay them over [`Own::track`].
    pub fn things(
        &self,
        places: impl IntoIterator<Item = impl Into<Bounds<Pixels>>>,
    ) -> Vec<AnyElement> {
        let places = places.into_iter().map(Into::into);
        match &self.reporter {
            Some(reporter) => self.said.things(reporter, places),
            None => self.said.things(&Reporter::none(), places),
        }
    }
}

/// The id of a picture: GPUI tells assistive technology only of what has one.
fn id(described: &Described) -> SharedString {
    described.name().unwrap_or_else(|| "picture".into())
}

impl RenderOnce for Pictured {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        match self.0 {
            What::Nothing => gpui::Empty.into_any_element(),
            What::Told(element) => element,
            What::Own {
                described,
                reporter,
                draw,
            } => {
                let id = id(&described);
                let own = Own {
                    said: described.of_a_panel(),
                    reporter,
                };
                let picture = draw(&own, window, cx);
                let Own { said, reporter } = own;
                // Nobody is told of a holder, and it holds no hand.
                if said.kind == Kind::Holder {
                    return said.put_plain(picture).into_any_element();
                }
                said.put_on(picture.id(id), reporter.as_ref())
                    .into_any_element()
            }
        }
    }
}
