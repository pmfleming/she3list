//! Probe: to_be_bytes, from_be_bytes, arrays by value
pub fn enc(x: u16) -> [u8; 2] { x.to_be_bytes() }
pub fn dec(a: [u8; 2]) -> u16 { u16::from_be_bytes(a) }
pub fn upd(mut a: [u8; 4], i: usize) -> [u8; 4] { if i < 4 { a[i] = 1; } a }
