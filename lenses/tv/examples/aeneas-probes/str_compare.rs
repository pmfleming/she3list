//! Probe: &str equality and match on string literals
pub fn is_ok(s: &str) -> bool { s == "ok" }
pub fn kind(s: &str) -> u8 { match s { "wifi" => 1, "wired" => 2, _ => 0 } }
