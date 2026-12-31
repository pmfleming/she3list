//! Probe: Vec push, len, index, last element
pub fn push_twice(v: &mut Vec<u32>, x: u32) { v.push(x); v.push(x); }
pub fn get_or_zero(v: &Vec<u32>, i: usize) -> u32 { if i < v.len() { v[i] } else { 0 } }
pub fn set_at(v: &mut Vec<u32>, i: usize, x: u32) { if i < v.len() { v[i] = x; } }
pub fn fresh(n: usize) -> Vec<u32> { let mut v = Vec::with_capacity(n); v.push(1); v }
