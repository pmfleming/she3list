//! Probe: Option methods: is_some, unwrap_or, map, and_then, take, ok_or
pub fn is_some(o: Option<u32>) -> bool { o.is_some() }
pub fn unwrap_or(o: Option<u32>) -> u32 { o.unwrap_or(3) }
pub fn map(o: Option<u32>) -> Option<bool> { o.map(|x| x > 3) }
pub fn and_then(o: Option<u32>) -> Option<u32> { o.and_then(|x| if x > 3 { Some(x) } else { None }) }
pub fn take(o: &mut Option<u32>) -> Option<u32> { o.take() }
pub fn ok_or(o: Option<u32>) -> Result<u32, bool> { o.ok_or(false) }
