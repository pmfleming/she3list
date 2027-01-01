//! Why something cannot be used now.
//!
//! A reason is made in one way: from a [`Because`], a sentence that is written out in the
//! source with `{}` where a name goes. [`because!`](crate::because) counts its words while
//! the program is compiled, so a sentence that is too long does not compile. What sleeps
//! holds a [`Reason`], so nothing can sleep without one.

use std::fmt;

use gpui::SharedString;

/// So many words a reason has at most. A name that is filled in counts as one.
pub const MOST: usize = 8;

/// How many words a sentence has. A `{}` is one, and a sign that stands alone is none.
pub const fn words(sentence: &str) -> usize {
    let (bytes, mut at, mut count, mut within) = (sentence.as_bytes(), 0, 0, false);
    while at < bytes.len() {
        let byte = bytes[at];
        // The signs of other languages begin with these bytes, a dot in the middle and a
        // dash do not.
        let letter = byte.is_ascii_alphanumeric() || matches!(byte, b'{' | 0xc3..=0xe1 | 0xe3..);
        if letter && !within {
            count += 1;
        }
        within = !byte.is_ascii_whitespace() && (within || letter);
        at += 1;
    }
    count
}

/// A sentence that says why something cannot be used now, before the names are filled in.
/// [`because!`](crate::because) makes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Because(&'static str);

impl Because {
    /// For [`because!`](crate::because), which calls it while the program is compiled.
    #[doc(hidden)]
    pub const fn new(sentence: &'static str) -> Self {
        assert!(
            words(sentence) <= MOST,
            "why something sleeps is said in at most 8 words: say it shorter"
        );
        assert!(words(sentence) > 0, "a reason has words");
        Self(sentence)
    }

    /// The sentence with its `{}`.
    pub const fn sentence(self) -> &'static str {
        self.0
    }

    /// How many words it has. A name counts as one.
    pub const fn words(self) -> usize {
        words(self.0)
    }
}

/// A sentence that says why something cannot be used now. With more than 8 words it does
/// not compile:
///
/// ```compile_fail
/// kit::because!("This one has nine words and one too many");
/// ```
///
/// A name that is filled in later counts as one word:
///
/// ```
/// let because = kit::because!("{} is not joined");
/// assert_eq!(because.words(), 4);
/// ```
#[macro_export]
macro_rules! because {
    ($sentence:literal) => {
        const { $crate::reason::Because::new($sentence) }
    };
}

/// Why something cannot be used now, as it is said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    text: SharedString,
    words: usize,
}

impl Reason {
    /// The sentence with these names in place of its `{}`.
    pub fn new(because: Because, names: &[&str]) -> Self {
        let text = names
            .iter()
            .fold(because.sentence().to_owned(), |it, name| {
                it.replacen("{}", name, 1)
            });
        Self::counted(text, because.words())
    }

    /// A sentence that is complete already, and how many words it has without the names
    /// in it. For `ui/frame`, which says a [`Because`] in other words and passes on the
    /// sentences of the engine. Everybody else takes [`because!`](crate::because).
    pub fn counted(text: impl Into<SharedString>, words: usize) -> Self {
        Self {
            text: text.into(),
            words,
        }
    }

    /// This sentence inside another one, which has one `{}`. All words of both count.
    #[must_use]
    pub fn within(self, because: Because) -> Self {
        let mut letters = self.text.chars();
        let first = letters.next().into_iter().flat_map(char::to_lowercase);
        let inner: String = first.chain(letters).collect();
        Self {
            words: because.words() - 1 + self.words,
            ..Self::new(because, &[&inner])
        }
    }

    /// The sentence.
    pub fn text(&self) -> &SharedString {
        &self.text
    }

    /// How many words it has. A name counts as one.
    pub fn words(&self) -> usize {
        self.words
    }
}

impl From<Because> for Reason {
    fn from(because: Because) -> Self {
        Self::new(because, &[])
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::{Reason, words};

    #[test]
    fn a_name_is_one_word_and_a_sign_is_none() {
        for (sentence, count) in [
            ("", 0),
            ("Not now", 2),
            ("  Not   now ", 2),
            ("Save it first: Alt A", 5),
            ("{} has just begun · press again", 6),
            ("Später – it's 8-bit", 3),
            ("·", 0),
        ] {
            assert_eq!(words(sentence), count, "{sentence:?}");
        }
        let long = "Moss by the window on the left";
        let reason = Reason::new(crate::because!("{} is not joined"), &[long]);
        assert_eq!(reason.to_string(), format!("{long} is not joined"));
        assert_eq!(reason.words(), 4);
        let both = reason.within(crate::because!("Wait: {}"));
        assert_eq!(
            both.to_string(),
            "Wait: moss by the window on the left is not joined"
        );
        assert_eq!(both.words(), 5);
    }
}
