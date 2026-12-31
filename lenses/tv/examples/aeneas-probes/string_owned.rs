//! Probe: String: new, push_str, push, len, clone, a String field
pub struct Draft { pub text: String, pub cursor: usize }
pub fn new() -> Draft { Draft { text: String::new(), cursor: 0 } }
pub fn append(d: &mut Draft, s: &str) { d.text.push_str(s); }
pub fn key(d: &mut Draft, c: char) { d.text.push(c); }
pub fn len(d: &Draft) -> usize { d.text.len() }
