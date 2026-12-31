//! Probe: integer helpers: min, max, clamp, abs_diff, rem_euclid, pow, try_from
pub fn min(a: usize, b: usize) -> usize { a.min(b) }
pub fn clamp(a: usize, lo: usize, hi: usize) -> usize { a.clamp(lo, hi) }
pub fn abs_diff(a: u32, b: u32) -> u32 { a.abs_diff(b) }
pub fn rem_euclid(a: i32, b: i32) -> i32 { a.rem_euclid(b) }
pub fn pow(a: u32) -> u32 { a.pow(2) }
pub fn try_from(a: u32) -> Option<u8> { u8::try_from(a).ok() }
