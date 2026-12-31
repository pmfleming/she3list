//! Probe: interior mutability: Cell, RefCell
use std::cell::{Cell, RefCell};
pub fn bump(c: &Cell<u32>) { c.set(c.get().wrapping_add(1)); }
pub fn read(c: &RefCell<u32>) -> u32 { *c.borrow() }
