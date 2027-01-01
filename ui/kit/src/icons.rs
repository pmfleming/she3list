//! The design's icons, generated from `design/icons`.
//!
//! No component: it holds the signs and the pictures of the design.

use gpui::{Img, IntoElement, Pixels, Rgba, Styled as _, StyledImage as _, Svg, img, svg};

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
}

impl Icon {
    /// The icon at `size`; `colour` is used by signs only.
    pub fn draw(self, size: Pixels, colour: Rgba) -> gpui::AnyElement {
        match self {
            Self::Sign(name) => sign(name, size, colour).into_any_element(),
            Self::Art(name) => art(name, size).into_any_element(),
        }
    }
}

impl Icon {
    /// The icon without its colours, for what does not answer.
    pub fn draw_grey(self, size: Pixels, colour: Rgba) -> gpui::AnyElement {
        match self {
            Self::Sign(name) => sign(name, size, colour).into_any_element(),
            Self::Art(name) => art(name, size).grayscale(true).into_any_element(),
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
