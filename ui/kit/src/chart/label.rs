//! Places for words and numbers, so that no two of them touch, and the room around a chart
//! that they stand in.
//!
//! No component: it holds room for words on a chart, and around it.

use gpui::{Bounds, Pixels, point, px};

/// A box, in pixels from the top left of a drawing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    /// Its left edge.
    pub left: f32,
    /// Its upper edge.
    pub top: f32,
    /// Its right edge.
    pub right: f32,
    /// Its lower edge.
    pub bottom: f32,
}

impl From<Area> for Bounds<Pixels> {
    fn from(area: Area) -> Self {
        let corner = |x, y| point(px(x), px(y));
        Self::from_corners(corner(area.left, area.top), corner(area.right, area.bottom))
    }
}

impl Area {
    /// Is there less than `room` between them, on both axes?
    pub fn touches(&self, other: &Self, room: f32) -> bool {
        self.left < other.right + room
            && other.left < self.right + room
            && self.top < other.bottom + room
            && other.top < self.bottom + room
    }

    /// Is this place in it?
    pub fn holds(&self, (x, y): (f32, f32)) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }

    /// Does it lie in the other one?
    pub fn is_in(&self, other: &Self) -> bool {
        self.left >= other.left
            && self.right <= other.right
            && self.top >= other.top
            && self.bottom <= other.bottom
    }
}

/// Room around the ground, and what is on it. Without one a chart finds its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Margins {
    /// At the left, for the names of the heights.
    pub left: f32,
    /// Above.
    pub top: f32,
    /// At the right, after what comes.
    pub right: f32,
    /// At the foot, for the names of the times.
    pub foot: f32,
    /// For what comes, between the ground and the right margin.
    pub ahead: f32,
}

/// What has its place already.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    within: Area,
    room: f32,
    areas: Vec<Area>,
}

impl Taken {
    /// Nothing yet. All must lie in `within`, `room` pixels apart.
    pub fn new(within: Area, room: f32) -> Self {
        Self {
            within,
            room,
            areas: Vec::new(),
        }
    }

    /// Takes a place, whatever is there.
    pub fn block(&mut self, area: Area) {
        self.areas.push(area);
    }

    /// Is the place free?
    pub fn is_free(&self, area: &Area) -> bool {
        area.is_in(&self.within) && !self.areas.iter().any(|it| it.touches(area, self.room))
    }

    /// Takes the first of these places that is free. `None`: it has to be left out.
    pub fn first(&mut self, places: impl IntoIterator<Item = Area>) -> Option<Area> {
        let free = places.into_iter().find(|area| self.is_free(area))?;
        self.areas.push(free);
        Some(free)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn area() -> impl Strategy<Value = Area> {
        (0..500i32, 0..300i32, 1..90i32, 1..30i32).prop_map(|(left, top, width, height)| {
            let [left, top, width, height] = [left, top, width, height].map(|it| it as f32);
            Area {
                left,
                top,
                right: left + width,
                bottom: top + height,
            }
        })
    }

    proptest! {
        /// `chart.names.apart`, for what is placed one after the other.
        #[test]
        fn what_is_placed_never_touches(
            wanted in proptest::collection::vec(proptest::collection::vec(area(), 1..5), 1..40),
        ) {
            let all = Area { left: 0., top: 0., right: 520., bottom: 310. };
            let mut taken = Taken::new(all, 3.);
            let mut placed: Vec<Area> = Vec::new();
            for places in wanted {
                let free = places.iter().any(|it| taken.is_free(it));
                let got = taken.first(places);
                prop_assert_eq!(got.is_some(), free);
                if let Some(area) = got {
                    prop_assert!(area.is_in(&all));
                    prop_assert!(!placed.iter().any(|it| it.touches(&area, 3.)));
                    placed.push(area);
                }
            }
        }
    }
}
