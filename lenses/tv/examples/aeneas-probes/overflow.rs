//! Probe: integer overflow: plain, wrapping, checked, saturating, casts, shifts
pub fn plain(a: u32, b: u32) -> u32 { a + b }
pub fn wrapping(a: u32, b: u32) -> u32 { a.wrapping_add(b) }
pub fn checked(a: u32, b: u32) -> Option<u32> { a.checked_add(b) }
pub fn saturating(a: usize, b: usize) -> usize { a.saturating_sub(b) }
pub fn overflowing(a: u8, b: u8) -> (u8, bool) { a.overflowing_add(b) }
pub fn narrow(a: u32) -> u8 { a as u8 }
pub fn signed(a: i32) -> i32 { -a }
pub fn divide(a: u32, b: u32) -> u32 { a / b }
pub fn shift(a: u32, b: u32) -> u32 { a << b }
