//! Probe: for over a range
pub fn sum(s: &[u32]) -> u32 { let mut t = 0u32; for i in 0..s.len() { t = t.wrapping_add(s[i]); } t }
