//! Probe: slice patterns and array destructuring
pub fn head(s: &[u32]) -> u32 { match s { [] => 0, [x] => *x, [x, ..] => *x } }
pub fn pair(a: [u8; 2]) -> u16 { let [hi, lo] = a; (hi as u16) * 256 + lo as u16 }
