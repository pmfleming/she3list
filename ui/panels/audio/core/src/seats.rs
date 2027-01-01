//! Which of many things have a seat on the picture.

/// So many fit.
pub const SEATS: usize = 7;

/// What is seen of a list.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Window {
    /// The first one that is seen. So many come before it.
    pub from: usize,
    /// How many are seen.
    pub shown: usize,
    /// How many come after them.
    pub after: usize,
}

/// The window on a list of so many. It stands where it stood, as far as that is possible,
/// but the marked one is always seen.
pub fn window(count: usize, from: usize, marked: Option<usize>) -> Window {
    if count <= SEATS {
        return Window {
            from: 0,
            shown: count,
            after: 0,
        };
    }
    let last = count.saturating_sub(SEATS);
    let mut from = if from > last { last } else { from };
    if let Some(at) = marked {
        if at < count {
            if at < from {
                from = at;
            }
            if at >= from.saturating_add(SEATS) {
                from = at.saturating_sub(SEATS).saturating_add(1);
            }
        }
    }
    Window {
        from,
        shown: SEATS,
        after: count.saturating_sub(from).saturating_sub(SEATS),
    }
}
