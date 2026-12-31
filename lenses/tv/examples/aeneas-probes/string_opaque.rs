//! Probe: a String that is only carried, never inspected
pub struct Row { pub label: String, pub id: u32 }
pub fn id(r: &Row) -> u32 { r.id }
pub fn relabel(r: Row, label: String) -> Row { Row { label, id: r.id } }
