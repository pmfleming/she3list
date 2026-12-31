//! Text as a plain list of numbers, one Unicode code point each.
//!
//! They are numbers and not `char`s because the translator to Lean cannot
//! work with characters beyond the simplest cases. `desk::words` turns
//! strings into such lists and back.
//!
//! Matching is exact. Whoever fills in a row or a search text folds the case
//! first, because what "lower case" means is a fact from outside.

use tv_contract::contract;

/// One character, by its number in Unicode.
pub type Letter = u32;

/// A text.
pub type Text = Vec<Letter>;

/// " "
pub const SPACE: Letter = 0x20;
/// "."
pub const FULL_STOP: Letter = 0x2e;
/// "/"
pub const SLASH: Letter = 0x2f;
/// "·"
pub const MIDDLE_DOT: Letter = 0xb7;
/// "…"
pub const ELLIPSIS: Letter = 0x2026;

/// Is the character one that separates words?
pub fn is_space(c: Letter) -> bool {
    // Tab, line feed, carriage return, and the space that does not break.
    c == SPACE || c == 0x09 || c == 0x0a || c == 0x0d || c == 0xa0
}

/// Does `needle` stand in `hay` at `at`?
pub fn stands_at(hay: &[Letter], needle: &[Letter], at: usize) -> bool {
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
pub fn index_of(hay: &[Letter], needle: &[Letter]) -> Option<usize> {
    let mut at = 0;
    while !stands_at(hay, needle, at) {
        // Not `at <= hay.len()` as the loop's condition: a counter that stops at
        // its end would never pass the longest text there can be.
        if at >= hay.len() {
            return None;
        }
        at = at.saturating_add(1);
    }
    Some(at)
}

/// Are the two texts the same?
#[contract(
    id = "kit.text.same",
    promise = "Two texts are the same if all their letters are, a copy has the letters of the original, and a part has those between its two ends.",
    statement = r#"
        (∀ (a b : Slice Std.U32), core.text.same a b = ok (decide (a = b))) ∧
          (∀ (a : Slice Std.U32), ∃ v, core.text.copy a = ok v ∧ v.val = a.val) ∧
          (∀ (a : Slice Std.U32) (i j : Std.Usize),
            ∃ v, core.text.part a i j = ok v ∧ v.val = a.val.extract i.val j.val)
    "#,
    tier = T4,
)]
pub fn same(a: &[Letter], b: &[Letter]) -> bool {
    a.len() == b.len() && stands_at(a, b, 0)
}

/// The words of a text, without the spaces between them.
pub fn words(text: &[Letter]) -> Vec<Text> {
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

/// The same text once more.
pub fn copy(text: &[Letter]) -> Text {
    part(text, 0, text.len())
}

/// The part of a text from `from` up to, but not including, `to`.
pub fn part(text: &[Letter], from: usize, to: usize) -> Text {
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
pub fn joined(mut text: Text, more: &[Letter]) -> Text {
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
#[derive(Clone, Copy)]
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq))]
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
