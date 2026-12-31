//! Probe: derive PartialOrd, Ord, Hash
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Priority(pub u8, pub u32);
pub fn less(a: &Priority, b: &Priority) -> bool { a < b }
pub fn biggest(a: Priority, b: Priority) -> Priority { a.max(b) }
