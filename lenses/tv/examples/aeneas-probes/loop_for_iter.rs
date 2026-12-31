//! Probe: for over a slice iterator and over iter_mut
pub fn sum(s: &[u32]) -> u32 { let mut t = 0u32; for x in s { t = t.wrapping_add(*x); } t }
pub fn sum_vec(s: &Vec<u32>) -> u32 { let mut t = 0u32; for x in s.iter() { t = t.wrapping_add(*x); } t }
pub fn zero(s: &mut [u32]) { for x in s.iter_mut() { *x = 0; } }
