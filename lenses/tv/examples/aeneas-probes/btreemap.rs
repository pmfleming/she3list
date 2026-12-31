//! Probe: BTreeMap
use std::collections::BTreeMap;
pub fn put(m: &mut BTreeMap<u32, u32>, k: u32, v: u32) { m.insert(k, v); }
