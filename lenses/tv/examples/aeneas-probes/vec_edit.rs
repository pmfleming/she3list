//! Probe: Vec editing: pop, insert, remove, truncate, clear, is_empty
pub fn pop(v: &mut Vec<u32>) -> Option<u32> { v.pop() }
pub fn insert(v: &mut Vec<u32>, i: usize, x: u32) { if i <= v.len() { v.insert(i, x); } }
pub fn remove(v: &mut Vec<u32>, i: usize) -> Option<u32> { if i < v.len() { Some(v.remove(i)) } else { None } }
pub fn truncate(v: &mut Vec<u32>, n: usize) { v.truncate(n); }
pub fn clear(v: &mut Vec<u32>) { v.clear(); }
pub fn is_empty(v: &Vec<u32>) -> bool { v.is_empty() }
