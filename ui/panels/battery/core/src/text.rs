//! Texts as lists of code points, as `kit-core` has them. The core never looks into
//! one but to see whether two are the same.

/// One character, by its number in Unicode.
pub type Letter = u32;

/// A text.
pub type Text = Vec<Letter>;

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
