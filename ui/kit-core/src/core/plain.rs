//! Small things the standard library has too, written out in full.
//!
//! The translator to Lean has no model for the library's own versions of
//! these: comparing two `Option`s, `copied`, `Vec::pop`, `Vec::remove`,
//! `saturating_mul`, and the case of a letter.

use super::text::Letter;

/// Does it hold exactly this?
pub fn is<T: PartialEq + Copy>(held: Option<T>, wanted: T) -> bool {
    match held {
        Some(x) => x == wanted,
        None => false,
    }
}

/// Are both the same, or both empty?
pub fn alike<T: PartialEq + Copy>(a: Option<T>, b: Option<T>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x == y,
        (None, None) => true,
        _ => false,
    }
}

/// The other of the two.
pub fn opposite(b: bool) -> bool {
    if b { false } else { true }
}

/// The entry at a place, if there is one.
pub fn at<T: Copy>(list: &[T], place: usize) -> Option<T> {
    match list.get(place) {
        Some(x) => Some(*x),
        None => None,
    }
}

/// The product of two numbers, or the outermost number on its side.
pub fn times(a: i64, b: i64) -> i64 {
    match a.checked_mul(b) {
        Some(n) => n,
        None => {
            if (a < 0) == (b < 0) {
                i64::MAX
            } else {
                i64::MIN
            }
        }
    }
}

/// The same for wide numbers.
pub fn times_wide(a: i128, b: i128) -> i128 {
    match a.checked_mul(b) {
        Some(n) => n,
        None => {
            if (a < 0) == (b < 0) {
                i128::MAX
            } else {
                i128::MIN
            }
        }
    }
}

/// The digit a character stands for.
pub fn digit(c: Letter) -> Option<u32> {
    if c >= 0x30 && c <= 0x39 {
        Some(c.saturating_sub(0x30))
    } else {
        None
    }
}

/// Is it one of a to z?
pub fn is_small_letter(c: Letter) -> bool {
    c >= 0x61 && c <= 0x7a
}

/// A letter from A to Z as its small one; anything else as it is.
pub fn small(c: Letter) -> Letter {
    if c >= 0x41 && c <= 0x5a {
        c.saturating_add(0x20)
    } else {
        c
    }
}

/// Where a number stands in a list.
pub fn place_in(list: &[usize], wanted: usize) -> Option<usize> {
    let mut i = 0;
    while i < list.len() {
        if is(at(list, i), wanted) {
            return Some(i);
        }
        i = i.saturating_add(1);
    }
    None
}

/// The place after this one in a ring of `count`, or the one before.
pub fn around(now: Option<usize>, count: usize, forward: bool) -> usize {
    let last = count.saturating_sub(1);
    match now {
        None if forward => 0,
        None => last,
        Some(i) if forward => {
            if i >= last {
                0
            } else {
                i.saturating_add(1)
            }
        }
        Some(0) => last,
        Some(i) => i.saturating_sub(1),
    }
}
