//! Texts on their way to the engine and back.
//!
//! The engine keeps a text as a list of code points and counts places in them. GPUI
//! and the kit keep UTF-8 and count bytes.

use std::ops::Range;

use kit_core::core::text::{Selection, Text};
use kit_core::desk::words::letters;
use unicode_normalization::{UnicodeNormalization as _, char::is_combining_mark};

/// Stands for the end of a line in a note, until there is a box of several lines.
/// It is one letter, as the end of a line is, so all places stay the same.
const LINE_END: char = '¶';

/// A text as it is looked for: small letters without accents.
pub fn folded(text: &str) -> String {
    text.nfkd()
        .filter(|letter| !is_combining_mark(*letter))
        .flat_map(char::to_lowercase)
        // A capital may become a small letter with a mark of its own.
        .filter(|letter| !is_combining_mark(*letter))
        .collect()
}

/// Such a text for the engine: a name, a word or what is typed into the search.
pub fn folded_letters(text: &str) -> Text {
    letters(&folded(text))
}

/// A selection in bytes, with its caret at the start if `backward`, as the engine
/// counts it.
pub fn selection(text: &str, bytes: Range<usize>, backward: bool) -> Selection {
    let place = |byte: usize| text.char_indices().take_while(|(at, _)| *at < byte).count();
    Selection {
        start: place(bytes.start),
        end: place(bytes.end),
        backward: backward && !bytes.is_empty(),
    }
}

/// The bytes of a selection of the engine.
pub fn bytes(text: &str, chosen: Selection) -> Range<usize> {
    let byte = |place: usize| {
        let found = text.char_indices().nth(place);
        found.map_or(text.len(), |(at, _)| at)
    };
    byte(chosen.start)..byte(chosen.end)
}

/// The text of a note in a box of one line.
pub fn on_one_line(text: &str) -> String {
    text.replace('\n', &LINE_END.to_string())
}

/// The way back from [`on_one_line`].
pub fn in_lines(text: &str) -> String {
    text.replace(LINE_END, "\n")
}

/// What Shift and Enter write into a note in a box of one line.
pub(crate) fn line_end() -> String {
    LINE_END.to_string()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn case_and_accents_go() {
        assert_eq!(folded("Café ÅNGSTRÖM"), "cafe angstrom");
        assert_eq!(folded("İstanbul"), "istanbul");
        assert_eq!(folded("ﬁne ２"), "fine 2");
        assert_eq!(folded("東京 – ok"), "東京 – ok");
    }

    #[test]
    fn places_are_letters_there_and_bytes_here() {
        let text = "aé東b";
        let chosen = selection(text, 1..6, true);
        assert_eq!((chosen.start, chosen.end, chosen.backward), (1, 3, true));
        assert_eq!(bytes(text, chosen), 1..6);
        // A caret has no direction, and a place beyond the end is the end.
        assert!(!selection(text, 3..3, true).backward);
        assert_eq!(bytes(text, Selection::all(99)), 0..text.len());
    }

    proptest! {
        #[test]
        fn a_selection_comes_back(text in any::<String>(), a in 0usize..40, b in 0usize..40) {
            let count = text.chars().count();
            let (a, b) = (a.min(count), b.min(count));
            let chosen = Selection { start: a.min(b), end: a.max(b), backward: false };
            let bytes = bytes(&text, chosen);
            prop_assert!(text.get(bytes.clone()).is_some());
            let back = selection(&text, bytes, false);
            prop_assert_eq!((back.start, back.end), (chosen.start, chosen.end));
        }

        #[test]
        fn a_note_keeps_its_length(text in "[a-z\\n é]*") {
            let line = on_one_line(&text);
            prop_assert!(!line.contains('\n'));
            prop_assert_eq!(line.chars().count(), text.chars().count());
            prop_assert_eq!(in_lines(&line), text);
        }
    }
}
