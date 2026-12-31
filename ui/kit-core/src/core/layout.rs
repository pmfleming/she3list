//! Sizes and places on the screen, in whole pixels.

use super::view::Shape;

/// The width of the list, and of a panel that is as wide as one.
pub const LIST_WIDTH: u32 = 453;
/// The width of an open panel.
pub const OPEN_WIDTH: u32 = 1040;
/// The height of every panel.
pub const HEIGHT: u32 = 815;
/// The shortest scroll mark.
pub const LEAST_MARK: u32 = 24;
/// The space above and below a scroll mark, and beside the chosen line of a
/// long list.
pub const MARGIN: u32 = 4;
/// Both of them.
const BOTH_MARGINS: u32 = 8;

/// The height of one line in a long list, with the space under it.
pub const LINE: u32 = 36;
/// How far the page scrolls by one press of page down.
pub const PAGE_STEP: u32 = 300;

/// The width of a panel. Only this ever changes.
pub fn width(shape: Shape, shut: bool) -> u32 {
    match shape {
        Shape::Alone => LIST_WIDTH,
        Shape::Wide => OPEN_WIDTH,
        Shape::Open | Shape::Narrow => {
            if shut {
                LIST_WIDTH
            } else {
                OPEN_WIDTH
            }
        }
    }
}

/// How much a panel is scaled, as a fraction: (over, under). It is never
/// made larger, and nothing is scaled where there is no room at all.
pub fn scale(width: u32, room: u32) -> (u32, u32) {
    if width > room && room > 0 {
        (room, width)
    } else {
        (1, 1)
    }
}

/// A scroll mark: where it begins and how long it is, in pixels.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct ScrollMark {
    /// From the top of the window.
    pub top: u32,
    /// Its length.
    pub length: u32,
}

/// `a * b / c`, rounded down, never more than `most`.
fn share(a: u32, b: u32, c: u32, most: u32) -> u32 {
    // Two such numbers cannot overflow; the way out is never taken.
    let product = (a as u64).checked_mul(b as u64).unwrap_or(u64::MAX);
    match product.checked_div(c as u64) {
        Some(n) if n < (most as u64) => n as u32,
        Some(_) => most,
        None => 0,
    }
}

/// The scroll mark of a window `window` high, over content `content` high,
/// scrolled down by `scroll`. `None` if the content fits.
pub fn scroll_mark(window: u32, content: u32, scroll: u32) -> Option<ScrollMark> {
    if window == 0 || content <= window.saturating_add(2) {
        return None;
    }
    let track = window.saturating_sub(BOTH_MARGINS);
    let part = share(track, window, content, track);
    let length = if part < LEAST_MARK { LEAST_MARK } else { part };
    let free = track.saturating_sub(length);
    let hidden = content.saturating_sub(window);
    Some(ScrollMark {
        top: MARGIN.saturating_add(share(free, scroll, hidden, free)),
        length,
    })
}

/// Where a long list is scrolled to when it is drawn: its choice stands in
/// the middle, as far as the ends allow.
pub fn centred(line_top: u32, line_height: u32, window: u32, content: u32) -> u32 {
    let above = window.saturating_sub(line_height).checked_div(2);
    let to = line_top.saturating_sub(above.unwrap_or(0));
    let most = content.saturating_sub(window);
    if to > most { most } else { to }
}

/// Where a long list is scrolled to when its choice moves: just far enough to
/// show it.
pub fn kept_in_view(line_top: u32, window: u32, scroll: u32) -> u32 {
    if line_top < scroll.saturating_add(MARGIN) {
        return line_top.saturating_sub(MARGIN);
    }
    let bottom = line_top.saturating_add(LINE);
    if bottom > scroll.saturating_add(window) {
        return bottom.saturating_sub(window);
    }
    scroll
}
