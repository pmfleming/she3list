//! What the pages have in common: tiles, words and places on a board.

use gpui::{Rgba, SharedString};
use kit::chart::{From, Letters, Mark, Paint, Pen};
use kit::theme::mix;
use kit::tokens::{Palette, radius};

/// How wide a page is.
pub const WIDE: f32 = 550.;
/// How high it is when the panel has its usual size.
pub const HIGH: f32 = 618.;
/// On a low screen its pictures get smaller, down to this. A page scrolls only if there is
/// less. This is what a screen that is 720 high leaves it.
pub const LOWEST: f32 = 459.;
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

/// A stroke through a sign of this size, for what cannot be used. `ground` is under it.
pub fn struck((x, y): (f32, f32), side: f32, (ink, ground): (Rgba, Rgba)) -> [Mark; 2] {
    let edge = side / 12.;
    let line = vec![(x + edge, y + edge), (x + side - edge, y + side - edge)];
    let mark = |wide, ink| Mark::Line(line.clone(), Pen::new(wide, ink));
    [mark(6., ground), mark(2., ink)]
}

/// A hue on a tile, `share` strong.
pub fn on_tile(ink: Rgba, share: f32, colours: &Palette) -> Rgba {
    mix(ink, share, colours.card)
}

/// How high a page is where there is so much room.
pub fn high_in(room: f32) -> f32 {
    room.floor().clamp(LOWEST, HIGH)
}

/// Something on a page that is `high`: `low` on the lowest one, `usual` on the usual one,
/// and in between on all others.
pub fn between(high: f32, low: f32, usual: f32) -> f32 {
    let share = ((high - LOWEST) / (HIGH - LOWEST)).clamp(0., 1.);
    low + (usual - low) * share
}

/// What was cut, whole, with the place where a part of it is.
pub type Cut = (Spot, String);

/// As much of a text as there is room for.
pub fn fitting(text: &str, room: f32, wide: &dyn Fn(&str) -> f32) -> String {
    if wide(text) <= room {
        return text.into();
    }
    let letters: Vec<char> = text.chars().collect();
    let cut = |n: usize| {
        letters[..n]
            .iter()
            .collect::<String>()
            .trim_end()
            .to_owned()
            + "…"
    };
    let all = (0..letters.len()).rev().map(cut);
    let mut fits = all.filter(|it| wide(it) <= room);
    fits.next().unwrap_or_default()
}

/// A name in one line, or in two if it is long. What is longer still is cut, and then the
/// second value is true.
pub fn in_two(text: &str, room: f32, wide: &dyn Fn(&str) -> f32) -> (Vec<String>, bool) {
    if wide(text) <= room {
        return (vec![text.into()], false);
    }
    // After a word if one fits, else within it.
    let ends = text.char_indices().map(|(at, _)| at).filter(|at| *at > 0);
    let ends: Vec<_> = ends
        .filter(|at| wide(text[..*at].trim_end()) <= room)
        .collect();
    let word = |at: &&usize| text[..**at].ends_with(char::is_whitespace);
    let end = ends
        .iter()
        .rfind(word)
        .or(ends.last())
        .copied()
        .unwrap_or(0);
    let (first, rest) = (text[..end].trim_end(), text[end..].trim_start());
    let second = fitting(rest, room, wide);
    let cut = second != rest;
    let both = [first.to_owned(), second]
        .into_iter()
        .filter(|it| !it.is_empty());
    (both.collect(), cut)
}

/// Is a place within an area?
pub fn holds([x, y, w, h]: Spot, at: (f32, f32)) -> bool {
    at.0 >= x && at.0 < x + w && at.1 >= y && at.1 < y + h
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn wide(text: &str) -> f32 {
        text.chars().count() as f32 * 7.
    }

    #[test]
    fn a_long_name_goes_on_after_a_word() {
        let cut = |text, room| in_two(text, room, &wide);
        assert_eq!(cut("Paper Boat", 100.), (vec!["Paper Boat".into()], false));
        let two = vec!["Paper".into(), "Boat".into()];
        assert_eq!(cut("Paper Boat", 50.), (two, false));
        let two = vec!["Paperb".into(), "oat".into()];
        assert_eq!(cut("Paperboat", 45.), (two, false));
        let two = vec!["Paper".into(), "Boat H…".into()];
        assert_eq!(cut("Paper Boat Harbour", 50.), (two, true));
    }

    proptest! {
        #[test]
        fn a_name_has_two_lines_at_most_and_says_if_something_is_missing(
            text in "[a-zé ]{0,60}", room in 0.0..300f32,
        ) {
            let text = text.trim();
            let (lines, cut) = in_two(text, room, &wide);
            prop_assert!(lines.len() <= 2);
            if !text.is_empty() && room >= 14. {
                prop_assert!(lines.iter().all(|it| wide(it) <= room));
            }
            let bare = |text: &str| text.chars().filter(|it| *it != ' ').collect::<String>();
            prop_assert_eq!(bare(&lines.concat()) != bare(text), cut);
        }
    }
}
