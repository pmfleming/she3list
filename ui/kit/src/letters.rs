//! Letters as people see them. One can be several characters: an "e" and its accent, or a
//! picture of a family. A text is only ever cut between two of them.
//!
//! No component: it holds letters as they are seen.

use unicode_segmentation::UnicodeSegmentation as _;

/// Where a text can be cut: before each letter, and at its end.
pub fn cuts(text: &str) -> Vec<usize> {
    let before = text.grapheme_indices(true).map(|it| it.0);
    before.chain([text.len()]).collect()
}

/// The first letter of a text, whole.
pub fn first(text: &str) -> &str {
    text.graphemes(true).next().unwrap_or_default()
}

/// A text of `most` characters at most. A longer one ends with "…", which counts too.
pub fn shortened(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.into();
    }
    let (mut out, mut room) = (String::new(), most.saturating_sub(1));
    for letter in text.graphemes(true) {
        let count = letter.chars().count();
        if count > room {
            break;
        }
        out += letter;
        room -= count;
    }
    out + "…"
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn a_letter_is_never_cut() {
        assert_eq!(first("e\u{301}le\u{300}ve"), "e\u{301}");
        assert_eq!(first(""), "");
        assert_eq!(cuts("ae\u{301}b"), [0, 1, 4, 5]);
        assert_eq!(shortened("abe\u{301}cd", 5), "abe\u{301}…");
        assert_eq!(shortened("abe\u{301}cd", 4), "ab…");
        assert_eq!(shortened("abe\u{301}c", 5), "abe\u{301}c");
    }

    proptest! {
        #[test]
        fn a_shortened_text_has_room_and_begins_like_the_whole(
            text in "([a-zé ]|e\u{301}|\u{1f469}\u{200d}\u{1f467}){0,40}", most in 1..60usize,
        ) {
            let short = shortened(&text, most);
            prop_assert!(short.chars().count() <= most);
            if short != text {
                let end = short.strip_suffix('…').unwrap().len();
                prop_assert!(text.starts_with(&short[..end]) && cuts(&text).contains(&end));
            }
        }
    }
}
