//! Probe: Vec bulk methods: vec![], retain, extend, clone, sort
pub fn macro_vec() -> Vec<u32> { vec![1, 2, 3] }
pub fn filled(n: usize) -> Vec<u8> { vec![0; n] }
pub fn retain(v: &mut Vec<u32>, k: u32) { v.retain(|x| *x != k); }
pub fn extend(v: &mut Vec<u32>, w: &[u32]) { v.extend_from_slice(w); }
pub fn dup(v: &Vec<u32>) -> Vec<u32> { v.clone() }
pub fn sort(v: &mut Vec<u32>) { v.sort(); }
