//! Probe: f32 arithmetic and comparison
pub fn lerp(a: f32, b: f32, t: f32) -> f32 { a + (b - a) * t }
pub fn inside(x: f32, w: f32) -> bool { x >= 0.0 && x < w }
