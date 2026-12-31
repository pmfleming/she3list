//! Probe: std::mem::replace, take and swap
pub fn replace(a: &mut u32, b: u32) -> u32 { std::mem::replace(a, b) }
pub fn swap(a: &mut u32, b: &mut u32) { std::mem::swap(a, b); }
pub fn take(a: &mut Vec<u32>) -> Vec<u32> { std::mem::take(a) }
