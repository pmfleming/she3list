//! What the pages have in common: tiles, words and places on a board.

use gpui::{Rgba, SharedString};
use kit::chart::{From, Letters, Mark, Paint};
use kit::theme::mix;
use kit::tokens::{Palette, radius};

/// How wide a page is.
pub const WIDE: f32 = 550.;
/// How high it is when the panel has its usual size.
pub const HIGH: f32 = 618.;
/// Between two tiles.
pub const GAP: f32 = 12.;

/// Left, top, width and height.
pub type Spot = [f32; 4];

/// A tile that pictures lie on.
pub fn tile(area: Spot, colours: &Palette) -> Mark {
    Mark::Box(area, f32::from(radius::CORNER), Paint::Flat(colours.tile))
}

/// Words on a board. The place is on the line they stand on.
pub fn words(
    at: (f32, f32),
    from: From,
    text: impl Into<SharedString>,
    letters: Letters,
    ink: Rgba,
) -> Mark {
    Mark::Words {
        at,
        from,
        text: text.into(),
        letters,
        ink,
    }
}

/// A hue on a tile, `share` strong.
pub fn on_tile(ink: Rgba, share: f32, colours: &Palette) -> Rgba {
    mix(ink, share, colours.card)
}

/// Is a place within an area?
pub fn holds([x, y, w, h]: Spot, at: (f32, f32)) -> bool {
    at.0 >= x && at.0 < x + w && at.1 >= y && at.1 < y + h
}
