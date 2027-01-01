//! The picture of a piece: whole, over the full width, and small and round.
//!
//! GPUI has no blur, so what a picture leaves free is filled with a second picture
//! that is made once, when the first one is: small, out of focus and darker.

use std::sync::Arc;

use gpui::{
    App, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Pixels, RenderImage,
    RenderOnce, Rgba, SharedString, Styled as _, StyledImage as _, Window, div, img, px,
};
use image::{Frame, RgbaImage};

use crate::declare::{Component, Declared, Described, Kind, State};
use crate::icons::{Sign, sign};
use crate::theme::{mix, palette};
use crate::tokens::{Hue, radius, size};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Artwork>];

/// How wide the ground behind a picture is made. It is out of focus anyway.
const SOFT: (u32, u32) = (130, 102);
/// How far that ground reaches beyond the place of the picture, so that its own
/// edges are never seen.
const BEYOND: f32 = 40.;
/// How bright it is.
const DIM: f32 = 0.5;

/// A picture that was read, ready to be drawn. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Picture {
    whole: Arc<RenderImage>,
    soft: Arc<RenderImage>,
    shape: f32,
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.whole, &other.whole)
    }
}

impl Picture {
    /// From red, green, blue and alpha, four bytes for each pixel, from the top left.
    /// `None` if that is not `width` times `height` pixels, or there are none.
    ///
    /// This looks at every pixel: call it away from the thread that draws if the
    /// picture is large.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        let pixels = RgbaImage::from_raw(width, height, rgba)?;
        if width == 0 || height == 0 {
            return None;
        }
        Some(Self {
            soft: ready(out_of_focus(&pixels)),
            shape: width as f32 / height as f32,
            whole: ready(pixels),
        })
    }
}

/// GPUI wants blue first.
fn ready(mut pixels: RgbaImage) -> Arc<RenderImage> {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![Frame::new(pixels)]))
}

/// The ground behind a picture: the picture itself, large enough to cover all, out of
/// focus and dim.
fn out_of_focus(pixels: &RgbaImage) -> RgbaImage {
    let (width, height) = (f32::from(size::ARTWORK_WIDTH), f32::from(size::ARTWORK));
    let (whole_w, whole_h) = (width + 2. * BEYOND, height + 2. * BEYOND);
    let scale = (whole_w / pixels.width() as f32).max(whole_h / pixels.height() as f32);
    let (cells_x, cells_y) = SOFT;
    // The colour at a place of the ground, as the mean of the pixels under it.
    let cell = (width / cells_x as f32 / scale).max(1.);
    let mean = |x: u32, y: u32| {
        let from = |at: u32, cells: u32, place: f32, all: u32| {
            let middle = (at as f32 + 0.5) / cells as f32 * place - place / 2.;
            all as f32 / 2. + middle / scale - cell / 2.
        };
        let left = from(x, cells_x, width, pixels.width());
        let top = from(y, cells_y, height, pixels.height());
        let step = cell / 3.;
        let mut sum = [0.; 3];
        for (dx, dy) in (0..9).map(|n| (n % 3, n / 3)) {
            let at = |from: f32, n: u32, all: u32| {
                (from + (n as f32 + 0.5) * step).clamp(0., all as f32 - 1.) as u32
            };
            let pixel =
                pixels.get_pixel(at(left, dx, pixels.width()), at(top, dy, pixels.height()));
            for (sum, part) in sum.iter_mut().zip(pixel.0) {
                *sum += f32::from(part) / 9.;
            }
        }
        sum
    };
    let mut cells: Vec<[f32; 3]> = (0..cells_x * cells_y)
        .map(|n| mean(n % cells_x, n / cells_x))
        .collect();
    // Three times a mean over a window is close to a blur of 26 pixels.
    for _ in 0..3 {
        smear(&mut cells, cells_x as usize, true);
        smear(&mut cells, cells_x as usize, false);
    }
    let bytes = cells.iter().flat_map(|cell| {
        let [r, g, b] = cell.map(|part| (part * DIM).round() as u8);
        [r, g, b, 255]
    });
    RgbaImage::from_raw(cells_x, cells_y, bytes.collect()).unwrap_or_default()
}

/// The mean over a window, along the lines or down the columns.
fn smear(cells: &mut [[f32; 3]], width: usize, along: bool) {
    const REACH: usize = 6;
    let height = cells.len() / width.max(1);
    let (lines, length) = if along {
        (height, width)
    } else {
        (width, height)
    };
    for line in 0..lines {
        let place = |at: usize| {
            if along {
                line * width + at
            } else {
                at * width + line
            }
        };
        let before: Vec<[f32; 3]> = (0..length).map(|at| cells[place(at)]).collect();
        for at in 0..length {
            let mut sum = [0.; 3];
            for near in 0..=2 * REACH {
                let from = (at + near).saturating_sub(REACH).min(length - 1);
                for (sum, part) in sum.iter_mut().zip(before[from]) {
                    *sum += part;
                }
            }
            cells[place(at)] = sum.map(|sum| sum / (2 * REACH + 1) as f32);
        }
    }
}

/// What stands for a piece: its picture, or a sign if it has none.
#[derive(Debug, Clone, PartialEq)]
pub enum Cover {
    /// Its own picture.
    Picture(Picture),
    /// The sign of its kind.
    Sign(Sign),
}

/// The picture of a piece over the whole width, never cut.
#[derive(IntoElement)]
pub struct Artwork {
    /// The picture.
    pub cover: Cover,
    /// The colour of a sign.
    pub hue: Hue,
    /// Whose it is, is gone.
    pub faded: bool,
    /// What it shows, for assistive technology.
    pub name: SharedString,
}

impl Component for Artwork {
    type Data = Self;
    const PURPOSE: &'static str = "The picture of a piece over the whole width, never cut.";
    const SCENES: &'static [&'static str] = &["artwork"];

    fn describe(data: &Self) -> Described {
        Described::new(Kind::Picture {
            name: data.name.clone(),
            value: None,
        })
        .is(State::Gone, data.faded)
    }
}

impl RenderOnce for Artwork {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self);
        let place = f32::from(size::ARTWORK_WIDTH) / f32::from(size::ARTWORK);
        let shown = match self.cover {
            Cover::Picture(picture) => {
                // Only a picture of nearly the same shape reaches the round corners.
                let free = f32::from(size::ARTWORK)
                    * if picture.shape < place {
                        (place - picture.shape) / 2.
                    } else {
                        (1. - place / picture.shape) / 2.
                    };
                let round = (radius::CORNER - px(free)).max(px(0.));
                div()
                    .size_full()
                    .child(
                        img(picture.soft)
                            .absolute()
                            .size_full()
                            .object_fit(ObjectFit::Fill)
                            .rounded(radius::CORNER),
                    )
                    .child(
                        img(picture.whole)
                            .absolute()
                            .size_full()
                            .object_fit(ObjectFit::Contain)
                            .rounded(round),
                    )
            }
            Cover::Sign(name) => {
                let hue = self.hue.rgba();
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(184.))
                            .rounded(radius::CORNER)
                            .bg(mix(hue, 0.14, colours.control))
                            .child(sign(name, px(94.), hue)),
                    )
            }
        };
        let picture = div()
            .id("artwork")
            .debug_selector(|| "artwork".into())
            .relative()
            .flex_none()
            // It reaches a little further than the lines under it.
            .mx(px(-2.))
            .mt(px(10.))
            .h(size::ARTWORK)
            .rounded(radius::CORNER)
            .bg(colours.control)
            .child(shown.opacity(if self.faded { 0.4 } else { 1. }));
        said.put_on(picture, None)
    }
}

/// The same, small and round.
pub fn round(cover: &Cover, across: Pixels, ground: Rgba, ink: Rgba) -> impl IntoElement + use<> {
    let shape = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(across)
        .rounded_full()
        .bg(ground);
    match cover {
        Cover::Picture(picture) => shape.child(
            img(picture.whole.clone())
                .size_full()
                .object_fit(ObjectFit::Cover)
                .rounded_full(),
        ),
        Cover::Sign(name) => shape.child(sign(*name, across * 0.62, ink)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_has_as_many_pixels_as_it_says() {
        assert!(Picture::new(2, 2, vec![0; 16]).is_some());
        assert!(Picture::new(2, 2, vec![0; 15]).is_none());
        assert!(Picture::new(0, 0, Vec::new()).is_none());
    }

    #[test]
    fn the_ground_is_the_same_colour_at_half_the_light() {
        let grey = RgbaImage::from_pixel(300, 100, image::Rgba([200, 100, 40, 255]));
        let ground = out_of_focus(&grey);
        assert_eq!(ground.dimensions(), SOFT);
        assert!(ground.pixels().all(|p| p.0 == [100, 50, 20, 255]));
    }
}
