//! Small things the standard library has too, written out in full.
//!
//! The translator to Lean has no model for the library's own versions of
//! these: comparing two `Option`s, `copied`, `Vec::pop`, `Vec::remove`,
//! `saturating_mul`, and the case of a letter.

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
pub fn digit(c: char) -> Option<u32> {
    let code = c as u32;
    if code >= 48 && code <= 57 {
        Some(code.saturating_sub(48))
    } else {
        None
    }
}

/// Is it one of a to z?
pub fn is_small_letter(c: char) -> bool {
    let code = c as u32;
    code >= 97 && code <= 122
}

/// A letter from A to Z as its small one; anything else as it is.
pub fn small(c: char) -> char {
    match c {
        'A' => 'a',
        'B' => 'b',
        'C' => 'c',
        'D' => 'd',
        'E' => 'e',
        'F' => 'f',
        'G' => 'g',
        'H' => 'h',
        'I' => 'i',
        'J' => 'j',
        'K' => 'k',
        'L' => 'l',
        'M' => 'm',
        'N' => 'n',
        'O' => 'o',
        'P' => 'p',
        'Q' => 'q',
        'R' => 'r',
        'S' => 's',
        'T' => 't',
        'U' => 'u',
        'V' => 'v',
        'W' => 'w',
        'X' => 'x',
        'Y' => 'y',
        'Z' => 'z',
        other => other,
    }
}
