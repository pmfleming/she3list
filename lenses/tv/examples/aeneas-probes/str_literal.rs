//! Probe: &str: constants, len, passing around
pub const TITLE: &str = "Display";
pub fn title() -> &'static str { TITLE }
pub fn len(s: &str) -> usize { s.len() }
pub fn is_empty(s: &str) -> bool { s.is_empty() }
