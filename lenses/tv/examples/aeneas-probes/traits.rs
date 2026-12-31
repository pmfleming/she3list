//! Probe: a trait with a default method, an impl, and a generic user
pub trait Focusable { const STEP: usize; fn len(&self) -> usize; fn is_empty(&self) -> bool { self.len() == 0 } }
pub struct Rows { pub n: usize }
impl Focusable for Rows { const STEP: usize = 1; fn len(&self) -> usize { self.n } }
pub fn last<T: Focusable>(t: &T) -> usize { if t.is_empty() { 0 } else { t.len() - 1 } }
pub fn last_row(r: &Rows) -> usize { last(r) }
