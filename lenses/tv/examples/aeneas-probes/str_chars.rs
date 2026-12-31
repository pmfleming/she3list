//! Probe: chars and bytes of a &str
pub fn first_is_digit(s: &str) -> bool { match s.as_bytes() { [b, ..] => *b >= 48 && *b <= 57, [] => false } }
pub fn count(s: &str) -> usize { s.chars().count() }
