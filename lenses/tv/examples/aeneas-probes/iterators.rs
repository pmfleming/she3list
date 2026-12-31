//! Probe: iterator adaptors: position, enumerate, any
pub fn position(s: &[u32], x: u32) -> Option<usize> { s.iter().position(|y| *y == x) }
pub fn any(s: &[u32]) -> bool { s.iter().any(|y| *y == 0) }
pub fn enumerate(s: &[u32]) -> usize { let mut t = 0; for (i, x) in s.iter().enumerate() { if *x == 0 { t = i; } } t }
