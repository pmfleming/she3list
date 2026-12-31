//! What the two pictures have in common: their size, and the places that are the same in
//! both, so that nothing moves when the other tab is opened.

use gpui::Rgba;
use kit::Art;
use kit::chart::{Area, From, Letters, Mark, Pen, Spot, Step};

/// How wide a picture is.
pub const WIDTH: f32 = 554.;
/// How high it is.
pub const HEIGHT: f32 = 616.;
/// Here a line goes out from under the large number to its place on the picture.
pub const LEADER: f32 = 158.;
/// The line that small round marks stand under the large number begin at.
const LEFT: f32 = 22.;

const fn part(value: u32, shift: u32) -> f32 {
    ((value >> shift) & 0xff) as f32 / 255.
}

const fn colour(value: u32) -> Rgba {
    Rgba {
        r: part(value, 16),
        g: part(value, 8),
        b: part(value, 0),
        a: 1.,
    }
}

/// The same colour, seen through.
pub const fn thin(ink: Rgba, a: f32) -> Rgba {
    Rgba { a, ..ink }
}

/// The ground of both.
pub const SKY: Rgba = colour(0x1a1f2e);
/// A moment that is not now.
pub const HELD: Rgba = colour(0xd9ba83);
/// Now.
pub const NOW: Rgba = colour(0xffffff);
/// Numbers that stand in the pictures.
pub const BRIGHT: Rgba = colour(0xeef1f7);
/// The hill of the hours, and the part of it that is day.
pub const HILL: Rgba = colour(0x313b50);
/// See [`HILL`].
pub const DAYLIGHT: Rgba = colour(0x566d89);
/// The air by its temperature, on the ground of the hours: frost, mild, warm.
pub const GROUND: [Rgba; 3] = [colour(0x8fabce), colour(0x50647f), colour(0x957a6c)];
/// The same on the bars of the days.
pub const BARS: [Rgba; 3] = [colour(0xb9cde6), colour(0x8aa1c0), colour(0xc79f8a)];
/// Clouds.
pub const CLOUD: Rgba = colour(0x7683a0);
/// Rain.
pub const DROP: Rgba = colour(0x8fb0de);
/// Snow.
pub const FLAKE: Rgba = BRIGHT;
/// Fog.
pub const MIST: Rgba = colour(0x8f98a8);
/// Letters on a ground that is as light as frost.
pub const DARK: Rgba = colour(0x152033);
/// A warm number in a row.
pub const WARM_INK: Rgba = colour(0xe0c48f);
/// A number below zero in a row.
pub const COLD_INK: Rgba = colour(0xa9bfe0);

/// Something that answers to the hand: where, and the number of the city.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// Where.
    pub area: Area,
    /// Which city.
    pub city: u32,
}

/// Words.
pub fn words(at: Spot, from: From, text: &str, letters: Letters, ink: Rgba) -> Mark {
    Mark::Words {
        at,
        from,
        text: text.to_owned().into(),
        letters,
        ink,
    }
}

/// The large number and the line of words under it.
pub fn head(large: &str, under: &str, ink: Rgba, soft: Rgba) -> [Mark; 2] {
    [
        words((15., 110.), From::Start, large, Letters::large(116.), ink),
        words(
            (LEFT, 142.),
            From::Start,
            under,
            Letters::new(18., 500.),
            soft,
        ),
    ]
}

/// The line from under the large number to `x`, and down to `y`.
pub fn leader(x: f32, y: f32, pen: Pen) -> Mark {
    let round = (x - LEFT).clamp(0., 16.);
    let mut way = vec![Step::To((LEFT, LEADER))];
    if round > 0. {
        way.extend([
            Step::Line((x - round, LEADER)),
            Step::Arc(round, (x, LEADER + round)),
        ]);
    }
    way.push(Step::Line((x, y.max(LEADER + round))));
    Mark::Way(way, pen)
}

/// A picture around a place.
pub fn art_at(art: Art, (x, y): Spot, side: f32) -> Mark {
    Mark::Art(art, (x - side / 2., y - side / 2.), side)
}
