//! Probe: shapes a list-editing panel needs, written only with modelled calls
pub fn without(v: &Vec<u32>, at: usize) -> Vec<u32> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < v.len() { if i != at { out.push(v[i]); } i += 1; }
    out
}
