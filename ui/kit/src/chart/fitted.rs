//! A picture that is drawn for one size, in a room that may be smaller.

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, IntoElement, Pixels, RenderOnce, Styled as _, Window,
    canvas, point, px, size,
};

use super::drawing::{Letters, Mark, Paint, Pen, Spot, Step};
use crate::declare::{Component, Declared, Described, Kind};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Fitted>];

/// By how much a picture of a size has to shrink to be seen whole in a room. It never
/// grows: 1 where there is room enough.
pub fn fit((width, height): (f32, f32), (wide, high): (f32, f32)) -> f32 {
    (wide / width).min(high / height).clamp(0.1, 1.)
}

/// The same marks for a picture so much smaller, or larger. Letters and lines too.
pub fn scaled(marks: Vec<Mark>, by: f32) -> Vec<Mark> {
    if by == 1. {
        return marks;
    }
    let spot = |(x, y): Spot| (x * by, y * by);
    let steps = |steps: Vec<Step>| -> Vec<Step> {
        let steps = steps.into_iter().map(|step| match step {
            Step::To(to) => Step::To(spot(to)),
            Step::Line(to) => Step::Line(spot(to)),
            Step::Arc(radius, to) => Step::Arc(radius * by, spot(to)),
            Step::Close => Step::Close,
        });
        steps.collect()
    };
    let paint = |paint| match paint {
        Paint::Flat(ink) => Paint::Flat(ink),
        Paint::Bands(bands) => {
            let bands = bands.into_iter().map(|(to, ink)| (to * by, ink));
            Paint::Bands(bands.collect())
        }
    };
    let pen = |pen: Pen| Pen {
        width: pen.width * by,
        dash: pen.dash.map(spot),
        ..pen
    };
    let area = |area: [f32; 4]| area.map(|side| side * by);
    let marks = marks.into_iter().map(|mark| match mark {
        Mark::Fill(way, colours) => Mark::Fill(steps(way), paint(colours)),
        Mark::Line(line, with) => Mark::Line(line.into_iter().map(spot).collect(), pen(with)),
        Mark::Way(way, with) => Mark::Way(steps(way), pen(with)),
        Mark::Strokes(lines, with) => {
            let lines = lines.into_iter().map(|(from, to)| (spot(from), spot(to)));
            Mark::Strokes(lines.collect(), pen(with))
        }
        Mark::Box(at, round, colours) => Mark::Box(area(at), round * by, paint(colours)),
        Mark::Frame(at, round, with) => Mark::Frame(area(at), round * by, pen(with)),
        Mark::Disc(middle, radius, ink) => Mark::Disc(spot(middle), radius * by, ink),
        Mark::Circle(middle, radius, with) => Mark::Circle(spot(middle), radius * by, pen(with)),
        Mark::Words {
            at,
            from,
            text,
            letters,
            ink,
        } => Mark::Words {
            at: spot(at),
            from,
            text,
            letters: Letters {
                size: letters.size * by,
                ..letters
            },
            ink,
        },
        Mark::Art(art, at, side) => Mark::Art(art, spot(at), side * by),
        Mark::Sign(sign, at, side, ink) => Mark::Sign(sign, spot(at), side * by, ink),
        Mark::Within(top, bottom, marks) => Mark::Within(top * by, bottom * by, scaled(marks, by)),
    });
    marks.collect()
}

type Draw = Box<dyn FnOnce(f32, &mut Window, &mut App) -> AnyElement>;

/// Shows something of a size in the middle of the room there is, smaller if it has to
/// be. It is told by how much, see [`fit`], and has to be of that size then.
#[derive(IntoElement)]
pub struct Fitted {
    natural: (f32, f32),
    draw: Draw,
}

impl Fitted {
    /// Something that is `natural` large where there is room.
    pub fn new(
        natural: (f32, f32),
        draw: impl FnOnce(f32, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        let draw = Box::new(draw);
        Self { natural, draw }
    }
}

impl Component for Fitted {
    type Data = Self;
    const PURPOSE: &'static str =
        "Shows something of a size in the middle of the room there is, smaller if it has to be.";
    const SCENES: &'static [&'static str] = &["state-time-main"];

    fn describe(_: &Self) -> Described {
        Described::new(Kind::Holder)
    }
}

impl RenderOnce for Fitted {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let Self { natural, draw } = self;
        // How much room there is, is known only once everything has its place.
        let place = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let room = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let by = fit(natural, room);
            let (wide, high) = (natural.0 * by, natural.1 * by);
            // A whole pixel, or lines that were made for pixels are blurred.
            let left = ((room.0 - wide) / 2.).max(0.).round();
            let top = ((room.1 - high) / 2.).max(0.).round();
            let mut child = draw(by, window, cx);
            let given = size(px(wide), px(high)).map(AvailableSpace::Definite);
            child.prepaint_as_root(bounds.origin + point(px(left), px(top)), given, window, cx);
            child
        };
        said.put_plain(
            canvas(place, |_, mut child, window, cx| child.paint(window, cx)).size_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        /// `chart.fits`
        #[test]
        fn a_fitted_picture_is_whole_and_no_larger_than_it_was(
            width in 50.0..900f32, height in 50.0..900f32,
            wide in 100.0..2000f32, high in 100.0..2000f32,
        ) {
            let by = fit((width, height), (wide, high));
            prop_assert!(by <= 1.);
            prop_assert!(width * by <= wide + 0.01 && height * by <= high + 0.01);
            prop_assert!(by == 1. || width * by > wide - 0.01 || height * by > high - 0.01);
        }
    }

    #[test]
    fn everything_of_a_mark_shrinks() {
        let ink = crate::tokens::DARK.accent;
        let marks = vec![Mark::Within(
            10.,
            20.,
            vec![
                Mark::Line(vec![(4., 8.)], Pen::dashes(2., (6., 4.), ink)),
                Mark::Box([2., 4., 6., 8.], 4., Paint::Bands(vec![(12., ink)])),
            ],
        )];
        let half = vec![Mark::Within(
            5.,
            10.,
            vec![
                Mark::Line(vec![(2., 4.)], Pen::dashes(1., (3., 2.), ink)),
                Mark::Box([1., 2., 3., 4.], 2., Paint::Bands(vec![(6., ink)])),
            ],
        )];
        assert_eq!(scaled(marks, 0.5), half);
    }
}
