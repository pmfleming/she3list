//! Text as a plain list of characters.
//!
//! Matching is exact. Whoever fills in a row or a search text folds the case
//! first, because what "lower case" means is a fact from outside.

/// A text.
pub type Text = Vec<char>;

/// Is the character one that separates words?
pub fn is_space(c: char) -> bool {
    c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\u{a0}'
}

/// Does `needle` stand in `hay` at `at`?
pub fn stands_at(hay: &[char], needle: &[char], at: usize) -> bool {
    let mut k = 0;
    while k < needle.len() {
        let Some(place) = at.checked_add(k) else {
            return false;
        };
        match (hay.get(place), needle.get(k)) {
            (Some(a), Some(b)) if *a == *b => {}
            _ => return false,
        }
        k = k.saturating_add(1);
    }
    true
}

/// The first place where `needle` stands in `hay`.
pub fn index_of(hay: &[char], needle: &[char]) -> Option<usize> {
    let mut at = 0;
    while at <= hay.len() {
        if stands_at(hay, needle, at) {
            return Some(at);
        }
        at = at.saturating_add(1);
    }
    None
}

/// Are the two texts the same?
pub fn same(a: &[char], b: &[char]) -> bool {
    a.len() == b.len() && stands_at(a, b, 0)
}

/// The words of a text, without the spaces between them.
pub fn words(text: &[char]) -> Vec<Text> {
    let mut all: Vec<Text> = Vec::new();
    let mut word: Text = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if let Some(c) = text.get(i) {
            if is_space(*c) {
                if !word.is_empty() {
                    all.push(word);
                    word = Vec::new();
                }
            } else {
                word.push(*c);
            }
        }
        i = i.saturating_add(1);
    }
    if !word.is_empty() {
        all.push(word);
    }
    all
}

/// The same text once more. (`clone` would do, but the translator has no
/// model for the clone of a character.)
pub fn copy(text: &[char]) -> Text {
    part(text, 0, text.len())
}

/// The part of a text from `from` up to, but not including, `to`.
pub fn part(text: &[char], from: usize, to: usize) -> Text {
    let mut out: Text = Vec::new();
    let mut i = from;
    while i < to && i < text.len() {
        if let Some(c) = text.get(i) {
            out.push(*c);
        }
        i = i.saturating_add(1);
    }
    out
}

/// `text` with `more` after it.
pub fn joined(mut text: Text, more: &[char]) -> Text {
    let mut i = 0;
    while i < more.len() {
        if let Some(c) = more.get(i) {
            text.push(*c);
        }
        i = i.saturating_add(1);
    }
    text
}

/// The chosen part of a text box. `start` is never after `end`; `backward`
/// tells which of the two the caret is at.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Selection {
    /// First chosen character.
    pub start: usize,
    /// One past the last chosen character.
    pub end: usize,
    /// The caret stands at `start`.
    pub backward: bool,
}

impl Selection {
    /// The caret at one place, nothing chosen.
    pub fn at(place: usize) -> Selection {
        Selection {
            start: place,
            end: place,
            backward: false,
        }
    }

    /// Everything chosen.
    pub fn all(len: usize) -> Selection {
        Selection {
            start: 0,
            end: len,
            backward: false,
        }
    }

    /// The same choice inside a text of `len` characters.
    pub fn within(self, len: usize) -> Selection {
        let end = if self.end > len { len } else { self.end };
        let start = if self.start > end { end } else { self.start };
        Selection {
            start,
            end,
            backward: self.backward,
        }
    }
}
