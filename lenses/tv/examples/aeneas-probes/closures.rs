//! Probe: closures passed to a generic function
pub fn apply<F: Fn(u32) -> bool>(f: F, x: u32) -> bool { f(x) }
pub fn use_it(k: u32) -> bool { apply(|x| x > k, 4) }
