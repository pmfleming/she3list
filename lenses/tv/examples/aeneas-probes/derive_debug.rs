//! Probe: derive Debug
#[derive(Debug)]
pub struct Item { pub id: u32 }
pub fn id(a: &Item) -> u32 { a.id }
