//! Probe: Option with match, if let, let else, ?
pub fn or_zero(o: Option<u32>) -> u32 { match o { Some(x) => x, None => 0 } }
pub fn if_let(o: Option<u32>) -> u32 { if let Some(x) = o { x } else { 7 } }
pub fn let_else(o: Option<u32>) -> u32 { let Some(x) = o else { return 0 }; x }
pub fn question(a: Option<u32>, b: Option<u32>) -> Option<u32> { let x = a?; let y = b?; if x > y { Some(x) } else { Some(y) } }
