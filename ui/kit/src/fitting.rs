//! As much of a text as there is room for.
//!
//! No component: it holds how a text is cut.

/// Where the longest beginning of a text ends that fits, with `more` after it. `None` if not
/// even that has room. It looks twice as far each time and then halves the way back: what is
/// measured hangs on the room, and not on the length of the text.
fn reaches(text: &str, more: &str, room: f32, wide: &dyn Fn(&str) -> f32) -> Option<usize> {
    let ends = text.char_indices().map(|(at, _)| at);
    let ends: Vec<_> = ends.chain([text.len()]).collect();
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

/// As much of a text as there is room for, with "…" if something is missing. Spaces at its
/// end are nothing to see, and are left out.
pub fn fitting(text: &str, room: f32, wide: &dyn Fn(&str) -> f32) -> String {
    if reaches(text, "", room, wide) == Some(text.len()) {
        return text.trim_end().into();
    }
    let end = reaches(text, "…", room, wide);
    end.map_or_else(String::new, |end| text[..end].trim_end().to_owned() + "…")
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn wide(text: &str) -> f32 {
        text.chars().count() as f32 * 7.
    }

    /// The longest beginning that fits, found by trying every one.
    fn tried(text: &str, room: f32) -> String {
        let text = text.trim_end();
        if wide(text) <= room {
            return text.into();
        }
        let ends = text.char_indices().map(|(at, _)| at).rev();
        let mut cuts = ends.map(|at| text[..at].trim_end().to_owned() + "…");
        cuts.find(|it| wide(it) <= room).unwrap_or_default()
    }

    proptest! {
        #[test]
        fn as_much_is_shown_as_fits(text in "[a-zé ]{0,60}", room in 0.0..500f32) {
            prop_assert_eq!(fitting(&text, room, &wide), tried(&text, room));
        }
    }
}
