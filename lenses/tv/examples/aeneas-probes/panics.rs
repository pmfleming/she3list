//! Probe: assert!, unwrap, expect, unreachable!, panic!
pub fn asserted(a: u32) -> u32 { assert!(a < 10); a }
pub fn unwrapped(o: Option<u32>) -> u32 { o.unwrap() }
pub fn expected(o: Option<u32>) -> u32 { o.expect("set") }
pub fn never(a: u32) -> u32 { if a == 3 { unreachable!() } else { a } }
pub fn result(r: Result<u32, u8>) -> Result<u32, u8> { let x = r?; if x > 3 { Err(1) } else { Ok(x) } }
