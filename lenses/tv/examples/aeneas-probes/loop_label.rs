//! Probe: break to an outer label
pub fn any(n: usize, m: usize, x: usize) -> bool { let mut hit = false; let mut i = 0; 'a: while i < n { let mut j = 0; while j < m { if i.wrapping_add(j) == x { hit = true; break 'a; } j += 1; } i += 1; } hit }
