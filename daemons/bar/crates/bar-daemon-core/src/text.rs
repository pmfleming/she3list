//! What other programs say has no end by itself.

/// At most so many bytes of it, and no half of a letter.
pub(crate) fn cut(mut text: String, most: u32) -> String {
    text.truncate(text.floor_char_boundary(most as usize));
    text
}
