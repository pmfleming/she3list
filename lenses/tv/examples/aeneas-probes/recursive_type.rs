//! Probe: Box and a recursive enum
pub enum List { Nil, Cons(u32, Box<List>) }
pub fn length(l: &List) -> u32 { match l { List::Nil => 0, List::Cons(_, t) => 1 + length(t) } }
