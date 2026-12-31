//! Probe: iterator map and collect
pub fn collect(s: &[u32]) -> Vec<bool> { s.iter().map(|x| *x > 1).collect() }
