//! Probe: a trait object
pub trait Named { fn id(&self) -> u32; }
pub fn call(x: &dyn Named) -> u32 { x.id() }
