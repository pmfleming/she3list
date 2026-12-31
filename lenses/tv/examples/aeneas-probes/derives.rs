//! Probe: derive Clone, Copy, PartialEq, Eq, Default
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Side { #[default] Left, Right }
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Item { pub id: u32, pub side: Side, pub tags: Vec<u8> }
pub fn same(a: &Item, b: &Item) -> bool { a == b }
pub fn dup(a: &Item) -> Item { a.clone() }
pub fn new() -> Item { Item::default() }
