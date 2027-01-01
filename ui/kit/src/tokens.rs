//! The design's values, generated from `design/tokens.toml`. Change them there.
//!
//! No component: it holds the numbers of the design.

use std::time::Duration;

use gpui::{Pixels, Rgba, px};

/// One step of the type scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextSpec {
    /// Font size.
    pub size: Pixels,
    /// Line height.
    pub line: Pixels,
    /// Font weight, 100 to 900.
    pub weight: f32,
}

include!(concat!(env!("OUT_DIR"), "/tokens.rs"));
