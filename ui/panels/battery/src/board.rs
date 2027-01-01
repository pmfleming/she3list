//! What the pages have in common: tiles, words and places on a board.

use frame::AROUND_BODY;
use gpui::{Rgba, SharedString};
use kit::chart::{From, Letters, Mark, Paint, Pen};
use kit::letters::cuts;
use kit::theme::mix;
use kit::tokens::{Palette, radius};

/// How wide a page is.
pub const WIDE: f32 = 550.;
/// How high it is when the panel has its usual size, which is 815.
pub const HIGH: f32 = 815. - AROUND_BODY;
/// On a low screen its pictures get smaller, down to this. A page scrolls only if there is
/// less. A screen that is 720 high leaves the panel 656.
pub const LOWEST: f32 = 656. - AROUND_BODY;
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

/// What a drawing says, in words, for who does not see it. Nothing else on the page says it.
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    /// Where it is drawn.
    pub at: Spot,
    /// What it is about. No other thing on the page is called so.
    pub name: String,
    /// All that stands there.
    pub value: String,
}

/// Several things on one line. What is empty is left out.
pub fn joined(all: impl IntoIterator<Item = String>) -> String {
    let all: Vec<_> = all.into_iter().filter(|it| !it.is_empty()).collect();
    all.join(" · ")
}

/// Where the longest beginning of a text ends that fits, with `more` after it. `None` if not
/// even that has room. It looks twice as far each time and then halves the way back: what is
/// measured hangs on the room, and not on the length of the text.
fn reaches(text: &str, more: &str, room: f32, wide: &dyn Fn(&str) -> f32) -> Option<usize> {
    let ends = cuts(text);
    let fits = |n: usize| wide(&(text[..ends[n]].trim_end().to_owned() + more)) <= room;
    if !fits(0) {
        return None;
    }
    let (mut good, mut step) = (0, 1);
    let last = ends.len() - 1;
    let mut bad = loop {
        if good == last {
            return Some(text.len());
        }
        let next = (good + step).min(last);
        if !fits(next) {
            break next;
        }
        (good, step) = (next, step * 2);
    };
    while bad - good > 1 {
        let middle = good.midpoint(bad);
        if fits(middle) {
            good = middle;
        } else {
            bad = middle;
        }
    }
    Some(ends[good])
}

/// As much of a text as there is room for.
pub fn fitting(text: &str, room: f32, wide: &dyn Fn(&str) -> f32) -> String {
    if reaches(text, "", room, wide) == Some(text.len()) {
        return text.into();
    }
    let end = reaches(text, "…", room, wide);
    end.map_or_else(String::new, |end| text[..end].trim_end().to_owned() + "…")
}

/// A name in one line, or in two if it is long. What is longer still is cut, and then the
/// second value is true.
pub fn in_two(text: &str, room: f32, wide: &dyn Fn(&str) -> f32) -> (Vec<String>, bool) {
    let end = reaches(text, "", room, wide).unwrap_or(0);
    if end == text.len() {
        return (vec![text.into()], false);
    }
    // After a word if one fits, else within it.
    let word = text[..end].char_indices().rfind(|it| it.1.is_whitespace());
    let end = word.map_or(end, |(at, letter)| at + letter.len_utf8());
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

    /// The reason for not sleeping is written by an application, and can be a whole book.
    #[test]
    fn a_long_text_is_not_measured_again_and_again() {
        let measured = std::cell::Cell::new(0);
        let wide = |text: &str| {
            measured.set(measured.get() + text.chars().count());
            wide(text)
        };
        for text in ["Paper Boat ".repeat(455), "paperboat".repeat(556)] {
            measured.set(0);
            let (lines, cut) = in_two(&text, 300., &wide);
            assert!(cut && lines.len() == 2);
            assert!(measured.get() < 2_000, "{} letters", measured.get());
        }
    }

    /// The longest beginning that fits, found by trying every one.
    fn tried(text: &str, room: f32) -> String {
        if wide(text) <= room {
            return text.into();
        }
        // An accent stays with its letter.
        let ends = text.char_indices().filter(|it| it.1 != '\u{301}');
        let ends = ends.map(|(at, _)| at).rev();
        let mut cuts = ends.map(|at| text[..at].trim_end().to_owned() + "…");
        cuts.find(|it| wide(it) <= room).unwrap_or_default()
    }

    proptest! {
        #[test]
        fn as_much_is_shown_as_fits(text in "([a-zé ]|[a-z]\u{301}){0,60}", room in 0.0..500f32) {
            let text = text.trim();
            prop_assert_eq!(fitting(text, room, &wide), tried(text, room));
        }

        #[test]
        fn a_name_has_two_lines_at_most_and_says_if_something_is_missing(
            text in "([a-zé ]|[a-z]\u{301}){0,60}", room in 0.0..300f32,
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
