//! Probe: return from inside a nested loop
pub fn any(n: usize, m: usize, x: usize) -> bool { let mut i = 0; while i < n { let mut j = 0; while j < m { if i.wrapping_add(j) == x { return true; } j += 1; } i += 1; } false }
