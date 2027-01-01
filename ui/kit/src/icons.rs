//! The design's icons, generated from `design/icons`.
//!
//! No component: it holds the signs and the pictures of the design, and the small battery.
//! `marks` is drawn by `Column`.

use gpui::{Img, IntoElement, Pixels, Rgba, Styled as _, StyledImage as _, Svg, canvas, img, svg};

use crate::chart::{Mark, Paint, Spot, Step, paint, scaled};
use crate::tokens::{Hue, battery};

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

/// A sign of `size` in `colour`.
pub fn sign(sign: Sign, size: Pixels, colour: Rgba) -> Svg {
    svg()
        .path(sign.path())
        .size(size)
        .flex_none()
        .text_color(colour)
}

/// A picture of `size`.
pub fn art(art: Art, size: Pixels) -> Img {
    let img = if size > DRAWN_SMALL {
        img(gpui::SharedString::from(format!("{LARGE}{}", art.path())))
    } else {
        img(art.path())
    };
    img.size(size).flex_none()
}

/// GPUI draws a picture once, at twice the size that its file gives: 64 pixels here. Up
/// to about this size it is shown from that.
const DRAWN_SMALL: Pixels = gpui::px(72.);

/// Before the path of a picture: the same, drawn three times as large. A small picture
/// is not shown from it, because it would be scaled down too far.
pub(crate) const LARGE: &str = "large/";

/// Either kind, for places that show both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// Drawn in the colour of the place.
    Sign(Sign),
    /// Drawn in its own colours.
    Art(Art),
    /// A battery that is as full as it says.
    Cell(Cell),
}

/// How it stands with a charge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fill {
    /// There is enough.
    #[default]
    Good,
    /// It is low.
    Low,
    /// It is nearly empty.
    Critical,
    /// Nobody knows it now.
    Quiet,
}

impl Fill {
    fn ink(self) -> Rgba {
        match self {
            Self::Good => Hue::Sage.rgba(),
            Self::Low => Hue::Sand.rgba(),
            Self::Critical => battery::CRITICAL,
            Self::Quiet => Hue::Stone.rgba(),
        }
    }
}

/// A small battery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// How full it is, in per cent.
    pub percent: u8,
    /// How it stands with that.
    pub fill: Fill,
    /// It is being charged.
    pub charges: bool,
}

impl Cell {
    /// For a drawing: in a square with this left upper corner and this side.
    pub(crate) fn marks(self, (left, top): Spot, side: f32) -> Vec<Mark> {
        // It is drawn on a ground of 32 pixels.
        let by = side / 32.;
        let (x, y) = (left / by, top / by);
        let high = 20. * f32::from(self.percent.min(100)) / 100.;
        let fill = Paint::Flat(self.fill.ink());
        let mut marks = vec![
            Mark::Box([x + 11.5, y + 1.5, 9., 4.], 1.5, Paint::Flat(battery::CAP)),
            Mark::Box([x + 6.5, y + 4., 19., 26.], 4.5, Paint::Flat(battery::CASE)),
            Mark::Box(
                [x + 9.5, y + 27. - high, 13., high],
                high.min(3.) / 2.,
                fill,
            ),
        ];
        if self.charges {
            let bolt = [
                (17.5, 9.),
                (11.5, 17.),
                (15.5, 17.),
                (14.5, 23.),
                (20.5, 15.),
                (16.5, 15.),
            ]
            .map(|(right, down)| (x + right, y + down));
            let mut steps: Vec<_> = bolt.into_iter().map(Step::Line).collect();
            steps[0] = Step::To(bolt[0]);
            steps.push(Step::Close);
            marks.push(Mark::Fill(steps, Paint::Flat(battery::BOLT)));
        }
        scaled(marks, by)
    }

    fn draw(self, size: Pixels) -> gpui::AnyElement {
        let marks = self.marks((0., 0.), f32::from(size));
        let picture = canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| paint(&marks, bounds.origin, window, cx),
        );
        picture.size(size).flex_none().into_any_element()
    }
}

impl Icon {
    /// The icon at `size`; `colour` is used by signs only.
    pub fn draw(self, size: Pixels, colour: Rgba) -> gpui::AnyElement {
        match self {
            Self::Sign(name) => sign(name, size, colour).into_any_element(),
            Self::Art(name) => art(name, size).into_any_element(),
            Self::Cell(cell) => cell.draw(size),
        }
    }
}

impl Icon {
    /// The icon without its colours, for what does not answer.
    pub fn draw_grey(self, size: Pixels, colour: Rgba) -> gpui::AnyElement {
        match self {
            Self::Sign(name) => sign(name, size, colour).into_any_element(),
            Self::Art(name) => art(name, size).grayscale(true).into_any_element(),
            Self::Cell(cell) => {
                let fill = Fill::Quiet;
                Cell { fill, ..cell }.draw(size)
            }
        }
    }
}

impl From<Sign> for Icon {
    fn from(sign: Sign) -> Self {
        Self::Sign(sign)
    }
}

impl From<Art> for Icon {
    fn from(art: Art) -> Self {
        Self::Art(art)
    }
}

impl From<Cell> for Icon {
    fn from(cell: Cell) -> Self {
        Self::Cell(cell)
    }
}
