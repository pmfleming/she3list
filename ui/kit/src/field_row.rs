//! A line of a page: a sign, a name, and what can be set.

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder,
    Pixels, RenderOnce, Rgba, SharedString, Styled as _, Window, canvas, div,
    prelude::FluentBuilder as _, px,
};

use crate::declare::{Component, Declared, Described, Kind, Reports, State, Typed};
use crate::icons::{Sign, sign};
use crate::reason::Reason;
use crate::ring;
use crate::seam::{Id, Part, Reporter, Spot};
use crate::status::Tone;
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{radius, size, space, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] =
    &[Declared::of::<Card>, Declared::of::<FieldRow>];

/// What the keyboard does with a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Marker {
    /// It is somewhere else.
    #[default]
    None,
    /// The marker is on it.
    On,
    /// It is being edited.
    Open,
}

/// What stands in the way of a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Trouble {
    /// Nothing.
    #[default]
    None,
    /// Its value is not one that can be saved.
    Invalid,
    /// Saving it failed.
    Failed,
    /// It is being saved.
    Saving,
    /// It waits until another one is saved.
    Waiting,
}

/// How the value takes its place.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum FieldShape {
    /// A box that fills the line, for text.
    #[default]
    Box,
    /// Plain text or a picture that fills the line.
    Bare,
    /// As wide as it needs, at the right end, for a switch or a number.
    End,
    /// Something higher than a line. The name stands beside its first part, which
    /// is this high.
    Tall(Pixels),
    /// A picture that is the whole field, this high: no sign and no name beside it.
    Whole(Pixels),
    /// The same, but it reaches further out, with room around it for the ring.
    Wide(Pixels),
    /// A picture that is the whole page, as high as the room there is.
    Page,
    /// Something under the name, as wide as the card.
    Under,
    /// Only the value: its name stands elsewhere.
    Only,
    /// Parts of a larger picture, which is as large as what is around the field. The
    /// marker stands at this place, its middle. What can be pressed says so itself, see
    /// [`crate::vessel::Grips`].
    Free(f32, f32),
}

/// The data of a field, without its value.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldData {
    /// Reported as [`Part::Field`].
    pub id: Id,
    /// Its sign.
    pub sign: Sign,
    /// Its name.
    pub name: SharedString,
    /// See [`Marker`].
    pub marker: Marker,
    /// See [`Trouble`].
    pub trouble: Trouble,
    /// Why it does not apply now. It still reports presses.
    pub asleep: Option<Reason>,
    /// See [`FieldShape`].
    pub shape: FieldShape,
    /// What stands there, if that is only words: [`Typed::secret`] of a secret, also while its
    /// letters are shown. A control or a picture is told by itself.
    pub words: Option<Typed>,
}

/// A line of a page: a sign, a name, and what can be set. Draws a [`FieldData`] around a
/// value.
#[derive(IntoElement)]
pub struct FieldRow {
    data: FieldData,
    value: AnyElement,
    end: Option<AnyElement>,
    name_width: Pixels,
    reporter: Reporter,
}

impl FieldRow {
    /// `value` is a [`crate::text_field::TextField`], a [`crate::switch::Switch`]
    /// or anything else that fits into the line.
    pub fn new(data: FieldData, value: impl IntoElement, reporter: &Reporter) -> Self {
        Self {
            data,
            value: value.into_any_element(),
            end: None,
            name_width: size::FIELD_NAME,
            reporter: reporter.clone(),
        }
    }

    /// How wide the place of its name is, if that is before the value.
    #[must_use]
    pub fn name_width(mut self, width: Pixels) -> Self {
        self.name_width = width;
        self
    }

    /// Something at the right end of the box, such as a button that shows a secret.
    #[must_use]
    pub fn end(mut self, end: impl IntoElement) -> Self {
        self.end = Some(end.into_any_element());
        self
    }
}

impl Component for FieldRow {
    type Data = FieldData;
    const PURPOSE: &'static str = "A line of a page: a sign, a name, and what can be set.";
    const SCENES: &'static [&'static str] = &["fields", "numbers", "choices"];

    fn describe(data: &FieldData) -> Described {
        let kind = Kind::Field {
            name: data.name.clone(),
            words: data.words.clone(),
        };
        // What can be pressed of a larger picture says so itself: this lies over all of it.
        let reports = match data.shape {
            FieldShape::Free(..) => Reports::Nothing,
            _ => Reports::Press(Part::Field(data.id, Spot::Whole)),
        };
        // What stands there does not know of it. If that is only words, the line says it.
        let trouble = data.trouble.told().filter(|_| data.words.is_none());
        let trouble = trouble.map(|(words, tone)| {
            let text = format!("{}: {words}", data.name).into();
            Described::new(Kind::Status { text, tone })
        });
        Described::new(kind)
            .asleep(data.asleep.clone())
            .is(State::Marked, data.marker == Marker::On)
            .is(State::Editing, data.marker == Marker::Open)
            .is(State::Invalid, data.trouble == Trouble::Invalid)
            .is(State::Failed, data.trouble == Trouble::Failed)
            .is(State::Saving, data.trouble == Trouble::Saving)
            .is(State::Waiting, data.trouble == Trouble::Waiting)
            .reports(reports)
            .with(trouble)
    }
}

impl RenderOnce for FieldRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self.data);
        let FieldData {
            id,
            sign: name_sign,
            name,
            marker,
            trouble,
            asleep,
            shape,
            words: _,
        } = self.data;
        let asleep = asleep.is_some();
        let at_work = marker != Marker::None;
        let band = match shape {
            FieldShape::Tall(band) => Some(band),
            _ => None,
        };
        let plain = |size| {
            let ink = if at_work {
                colours.accent_over
            } else {
                colours.ink_soft
            };
            sign(name_sign, size, ink).into_any_element()
        };
        let seat = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(size::SEAT_MARK)
            .h(size::SEAT_MARK)
            .child(match trouble {
                Trouble::Invalid => sign(Sign::Warn, size::SIGN, colours.error).into_any_element(),
                Trouble::Failed => sign(Sign::Failed, size::SIGN, colours.error).into_any_element(),
                Trouble::Saving => plain(size::SIGN_SMALL),
                _ => plain(size::SIGN),
            })
            .children((trouble == Trouble::Saving).then(|| {
                div().absolute().inset_0().child(ring::turning(
                    ("saving", id),
                    size::SEAT_MARK,
                    colours.accent_over,
                ))
            }))
            .children(asleep.then(|| slash(colours.ink_soft)));
        let ring = match (marker, trouble) {
            (_, Trouble::Invalid) => Some(colours.error),
            (Marker::Open, _) => Some(colours.accent_over),
            (_, Trouble::Failed) => Some(colours.error),
            _ => None,
        };
        let whole = match shape {
            FieldShape::Whole(height) | FieldShape::Wide(height) => Some(height),
            _ => None,
        };
        // Its sign and its ring say it, and here it is in words.
        let trouble_at = |x: Pixels, y: Pixels| {
            said.parts().map(move |said| {
                let place = div().id("trouble").absolute().top(y).left(x);
                said.put_on(place.size(size::SEAT_MARK), None)
            })
        };
        if let FieldShape::Free(x, y) = shape {
            let line = div()
                .id(("field", id))
                .debug_selector(|| format!("field-{id}"))
                .absolute()
                .inset_0()
                .children((marker == Marker::On).then(|| {
                    div()
                        .debug_selector(|| format!("marker-{id}"))
                        .absolute()
                        .left(px(x))
                        .top(px(y) - size::MARKER_HEIGHT / 2.)
                        .w(size::MARKER_WIDTH)
                        .h(size::MARKER_HEIGHT)
                        .rounded_full()
                        .bg(colours.accent_over)
                }));
            let line = line.child(self.value).children(trouble_at(px(x), px(y)));
            return said.put_on(line, Some(&self.reporter));
        }
        let value = match shape {
            FieldShape::Box => div()
                .relative()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .h(size::FIELD_BOX)
                .pl(px(17.))
                .pr(space::SMALL)
                .gap(space::TIGHT)
                .rounded(radius::CORNER)
                .bg(colours.control)
                .text(text::TEXT)
                .children(ring.map(around))
                .child(div().flex_1().min_w_0().child(self.value))
                .children(self.end),
            FieldShape::Whole(_) | FieldShape::Wide(_) | FieldShape::Page => div()
                .relative()
                .flex_1()
                .min_w_0()
                .map(|it| match whole {
                    Some(height) => it.h(height),
                    None => it.h_full(),
                })
                .child(self.value)
                // It has no name that could say so.
                .children(ring.map(|colour| {
                    let open = marker == Marker::Open;
                    around(colour).when(open, |it| it.debug_selector(|| format!("open-{id}")))
                })),
            FieldShape::Bare
            | FieldShape::Tall(_)
            | FieldShape::Under
            | FieldShape::Only
            | FieldShape::Free(..) => div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .text(text::TEXT)
                .child(self.value),
            FieldShape::End => div().flex().flex_none().items_center().child(self.value),
        };
        let value = if matches!(trouble, Trouble::Saving | Trouble::Waiting) {
            value.opacity(0.72)
        } else {
            value
        };
        let label = div().text(text::TEXT).text_color(colours.ink).truncate();
        let label = match shape {
            FieldShape::End => label.flex_1().min_w_0(),
            _ => label.flex_none().w(self.name_width),
        };
        let line = div()
            .id(("field", id))
            .debug_selector(|| format!("field-{id}"))
            .relative()
            .flex()
            .flex_none()
            .w_full()
            .gap(space::GAP)
            // One that is a picture as wide as the card says so in its own way.
            .opacity(match shape {
                FieldShape::Wide(_) | FieldShape::Page => 1.,
                _ if asleep => 0.45,
                _ => 1.,
            })
            .children((marker == Marker::On).then(|| {
                div()
                    .debug_selector(|| format!("marker-{id}"))
                    .absolute()
                    .left(px(match shape {
                        FieldShape::Whole(_) => -15.,
                        FieldShape::Wide(_) => -3.,
                        FieldShape::Page | FieldShape::Only => -11.,
                        _ => -13.,
                    }))
                    .map(|it| match shape {
                        // Beside the line, which is not in the middle.
                        FieldShape::Wide(_) => it.top(px(14.)),
                        FieldShape::Page | FieldShape::Only => {
                            it.top(gpui::relative(0.5)).mt(-size::MARKER_HEIGHT / 2.)
                        }
                        _ => {
                            let high = band.or(whole).unwrap_or(size::FIELD);
                            it.top((high - size::MARKER_HEIGHT) / 2. + px(2.))
                        }
                    })
                    .w(size::MARKER_WIDTH)
                    .h(size::MARKER_HEIGHT)
                    .rounded_full()
                    .bg(colours.accent_over)
            }));
        // Something the tests can ask for.
        let label = if marker == Marker::Open {
            label.debug_selector(|| format!("open-{id}"))
        } else {
            label
        };
        let line = match band {
            // The seat and the name fill the first part, whatever comes under it.
            Some(band) => line
                .items_start()
                .child(div().flex().items_center().h(band).child(seat))
                .child(label.child(name).line_height(band)),
            None if shape == FieldShape::Under => {
                let head = div()
                    .flex()
                    .items_center()
                    .gap(space::GAP)
                    .h(size::FIELD)
                    .child(seat)
                    .child(label.child(name));
                line.flex_col().gap(px(0.)).mb(space::ITEM).child(head)
            }
            None if matches!(shape, FieldShape::Wide(_)) => line.w_auto().mx(px(-10.)).mt(px(7.)),
            None if shape == FieldShape::Page => line.h_full(),
            None if shape == FieldShape::Only => line.h_full().items_center(),
            None if whole.is_some() => line.w_auto().mx(px(-2.)).my(px(6.)),
            None => line
                .min_h(size::FIELD)
                .items_center()
                .child(seat)
                .child(label.child(name)),
        };
        let line = line.child(value).children(trouble_at(px(0.), px(0.)));
        said.put_on(line, Some(&self.reporter))
    }
}

impl Trouble {
    /// That in words, and how it sounds.
    fn told(self) -> Option<(&'static str, Tone)> {
        Some(match self {
            Self::None => return None,
            Self::Invalid => ("Not valid", Tone::Error),
            Self::Failed => ("Not saved", Tone::Error),
            Self::Saving => ("Being saved", Tone::Busy),
            Self::Waiting => ("Waits to be saved", Tone::Warn),
        })
    }
}

/// A ring around a box, so that what is in it does not move.
fn around(colour: Rgba) -> Div {
    div()
        .absolute()
        .inset(-size::RING)
        .rounded(radius::CORNER)
        .border_2()
        .border_color(colour)
}

/// The line through the sign of a field that does not apply.
fn slash(colour: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let mut path = PathBuilder::stroke(px(2.));
            path.move_to(bounds.origin);
            path.line_to(bounds.bottom_right());
            if let Ok(path) = path.build() {
                window.paint_path(path, colour);
            }
        },
    )
    .absolute()
    .left(px(4.))
    .top(px(4.))
    .size(size::SIGN)
}

/// A card that holds the fields that belong together.
#[derive(IntoElement, Default)]
pub struct Card(Vec<AnyElement>);

impl gpui::ParentElement for Card {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.0.extend(elements);
    }
}

impl Component for Card {
    type Data = Self;
    const PURPOSE: &'static str = "A card that holds the fields that belong together.";
    const SCENES: &'static [&'static str] = &["fields", "numbers"];

    fn describe(_: &Self) -> Described {
        Described::new(Kind::Holder)
    }
}

impl RenderOnce for Card {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        said.put_plain(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w_full()
                .px(space::PAGE)
                .py(space::SMALL)
                .rounded(radius::CORNER)
                .bg(palette(cx).tile)
                .children(self.0),
        )
    }
}
