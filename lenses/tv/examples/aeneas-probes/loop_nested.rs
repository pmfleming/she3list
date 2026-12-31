//! Probe: nested loops
pub fn grid(n: usize, m: usize) -> usize { let mut t = 0usize; let mut i = 0; while i < n { let mut j = 0; while j < m { t = t.wrapping_add(1); j += 1; } i += 1; } t }
