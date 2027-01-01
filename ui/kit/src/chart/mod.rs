//! Charts. Three layers, each usable without the one above it:
//!
//! | Layer | What it is |
//! |---|---|
//! | [`Scale`], [`Curve`], [`Taken`] and their neighbours | Geometry: values to pixels and back, round steps, a smooth line that makes nothing up, places for numbers. Plain functions that need no window. |
//! | [`Mark`] and [`Drawing`] | A picture as a list of areas, lines, words and signs in pixels. The list is made by plain functions too, so a test can read what is drawn. |
//! | [`Chart`] | One value over time, ready to use: line, filled ground, colours by height, gaps, guides, numbers, a mark on the line; and beside them bars of a second measure, what comes after now, and a place somebody looks at. |
//!
//! A panel that needs a picture of its own, such as the hours of the weather, makes its
//! own list of marks from the same geometry. [`Fitted`] shows one that is made for one
//! size in a room that may be smaller. What they can and cannot draw is in
//! `ui/README.md`, "Charts".
//!
//! No component: it holds the names of the charts.

mod ahead;
mod bars;
pub(crate) mod drawing;
pub(crate) mod fitted;
pub(crate) mod graph;
mod label;
mod line;
mod scale;

pub use ahead::{Ahead, Mile, Place, Way, places};
pub use bars::{Bars, Upright, clear};
pub use drawing::{
    Drawing, From, Letters, Mark, Paint, Pen, Spot, Step, Wide, circle, measured, paint, slice,
    under, wide,
};
pub use fitted::{Fitted, fit, scaled};
pub use graph::{Chart, ChartData, Joined, Looked, Plan, Present, bands, low_high, trace};
pub use label::{Area, Margins, Taken};
pub use line::{Curve, curves};
pub use scale::{Scale, at_least, extent, round_step, ticks};
