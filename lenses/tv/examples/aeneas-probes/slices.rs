//! Probe: slices: len, index, get, first, swap, subslice
pub fn at(s: &[u32], i: usize) -> Option<u32> { if i < s.len() { Some(s[i]) } else { None } }
pub fn get(s: &[u32], i: usize) -> Option<&u32> { s.get(i) }
pub fn first(s: &[u32]) -> Option<&u32> { s.first() }
pub fn swap(s: &mut [u32], i: usize, j: usize) { s.swap(i, j); }
pub fn tail(s: &[u32]) -> &[u32] { if s.is_empty() { s } else { &s[1..] } }
