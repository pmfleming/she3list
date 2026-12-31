//! Probe: HashMap
use std::collections::HashMap;
pub fn has(m: &HashMap<u32, u32>, k: u32) -> bool { m.contains_key(&k) }
