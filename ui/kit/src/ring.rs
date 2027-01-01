//! Rings: how full something is, how much time is left, and that something is on
//! its way.

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Bounds, ElementId, IntoElement,
    ParentElement as _, PathBuilder, Pixels, RenderOnce, Rgba, Styled as _, Window, canvas, div,
    point, px,
};

use crate::declare::{Component, Declared, Described, Kind};
use crate::theme::palette;
use crate::tokens::motion;

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Ring>];

/// A ring that is filled clockwise from the top.
#[derive(IntoElement)]
pub struct Ring {
    share: Option<f32>,
    size: Pixels,
    stroke: Pixels,
    colour: Rgba,
    middle: Option<AnyElement>,
}

impl Ring {
    /// `share` is 0 to 1; without one nobody knows, and only the track is drawn.
    pub fn new(share: Option<f32>, size: Pixels, stroke: Pixels, colour: Rgba) -> Self {
        Self {
            share,
            size,
            stroke,
            colour,
            middle: None,
        }
    }

    /// What stands inside it.
    #[must_use]
    pub fn middle(mut self, middle: impl IntoElement) -> Self {
        self.middle = Some(middle.into_any_element());
        self
    }
}

impl Component for Ring {
    type Data = Self;
    const PURPOSE: &'static str = "A ring that is filled clockwise from the top.";
    const SCENES: &'static [&'static str] = &["lines", "toasts"];

    fn describe(_: &Self) -> Described {
        Described::new(Kind::Ornament)
    }
}

impl RenderOnce for Ring {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let track = palette(cx).control;
        let Self {
            share,
            size,
            stroke,
            colour,
            middle,
        } = self;
        let ring = canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                arc(bounds, stroke, 0., 1., track, window);
                if let Some(share) = share.map(|it| it.clamp(0., 1.)).filter(|it| *it > 0.) {
                    arc(bounds, stroke, 0., share, colour, window);
                    // The ends are round.
                    for end in [0., share] {
                        let middle = on_circle(bounds, stroke, end);
                        let half = point(stroke / 2., stroke / 2.);
                        let dot = Bounds::from_corners(middle - half, middle + half);
                        window.paint_quad(gpui::fill(dot, colour).corner_radii(stroke / 2.));
                    }
                }
            },
        );
        said.put_plain(
            div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(size)
                .child(ring.absolute().inset_0())
                .children(middle),
        )
    }
}

/// The place on the ring after this share of a turn from the top.
fn on_circle(bounds: Bounds<Pixels>, stroke: Pixels, share: f32) -> gpui::Point<Pixels> {
    let radius = (bounds.size.width - stroke) / 2.;
    let (sin, cos) = (share * std::f32::consts::TAU).sin_cos();
    bounds.center() + point(radius * sin, radius * -cos)
}

fn arc(
    bounds: Bounds<Pixels>,
    stroke: Pixels,
    from: f32,
    to: f32,
    colour: Rgba,
    window: &mut Window,
) {
    let mut path = PathBuilder::stroke(stroke);
    let steps = ((to - from) * 96.).ceil().max(2.) as usize;
    for step in 0..=steps {
        let share = from + (to - from) * step as f32 / steps as f32;
        let at = on_circle(bounds, stroke, share);
        if step == 0 {
            path.move_to(at);
        } else {
            path.line_to(at);
        }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
}

/// The ring that turns while something is on its way.
pub(crate) fn turning(id: impl Into<ElementId>, size: Pixels, ink: Rgba) -> AnyElement {
    div()
        .flex_none()
        .size(size)
        .with_animation(
            id,
            Animation::new(motion::TURN).repeat().with_max_fps(30.),
            move |ring, turn| {
                let draw = move |bounds, (), window: &mut Window, _: &mut App| {
                    // Three quarters of a circle, from the right at rest.
                    arc(bounds, px(2.), turn + 0.25, turn + 1., ink, window);
                };
                ring.child(canvas(|_, _, _| {}, draw).size_full())
            },
        )
        .into_any_element()
}
