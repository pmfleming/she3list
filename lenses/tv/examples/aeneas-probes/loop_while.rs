//! Probe: while loop over a slice, loop with break value
pub fn find(s: &[u32], x: u32) -> Option<usize> { let mut i = 0; while i < s.len() { if s[i] == x { return Some(i); } i += 1; } None }
pub fn count_down(mut n: u32) -> u32 { loop { if n == 0 { break 5; } n -= 1; } }
