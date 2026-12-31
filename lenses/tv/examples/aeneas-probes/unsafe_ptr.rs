//! Probe: a raw pointer read
pub fn read(p: *const u32) -> u32 { unsafe { *p } }
