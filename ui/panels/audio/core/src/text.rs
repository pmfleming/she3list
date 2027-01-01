//! Texts as lists of code points, as `kit-core` has them. The core never looks into
//! one but to see whether two are the same, and how long it is.

/// One character, by its number in Unicode.
pub type Letter = u32;

/// A text.
pub type Text = Vec<Letter>;

/// So long is a text from outside at most. Nothing in the panel has room for more: this is
/// about four lines of a tip.
pub const LONGEST: usize = 200;

/// Cuts a text that is longer than [`LONGEST`], and ends it with "…" then. What names a
/// program or a device is written by others, and can be of any length.
pub fn shorten(text: &mut Text) {
    if text.len() <= LONGEST {
        return;
    }
    let mut out: Text = Vec::new();
    while out.len() < LONGEST.saturating_sub(1) {
        match text.get(out.len()) {
            Some(c) => out.push(*c),
            None => break,
        }
    }
    out.push(0x2026);
    *text = out;
}

/// Are the two texts the same?
pub fn same(a: &Text, b: &Text) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) if *x == *y => {}
            _ => return false,
        }
        i = i.saturating_add(1);
    }
    true
}

/// A copy of a text.
pub fn copy(text: &Text) -> Text {
    let mut out: Text = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if let Some(c) = text.get(i) {
            out.push(*c);
        }
        i = i.saturating_add(1);
    }
    out
}

/// The same, but no longer than [`LONGEST`].
pub fn short_copy(text: &Text) -> Text {
    if text.len() <= LONGEST {
        return copy(text);
    }
    let mut out: Text = Vec::new();
    while out.len() <= LONGEST {
        match text.get(out.len()) {
            Some(c) => out.push(*c),
            None => break,
        }
    }
    shorten(&mut out);
    out
}
