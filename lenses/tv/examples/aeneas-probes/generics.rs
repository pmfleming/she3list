//! Probe: generic struct and function, const generics
pub struct Ring<T, const N: usize> { pub items: [T; N], pub at: usize }
impl<T: Copy, const N: usize> Ring<T, N> { pub fn current(&self) -> Option<T> { if self.at < N { Some(self.items[self.at]) } else { None } } }
