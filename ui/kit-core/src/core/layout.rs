//! Sizes and places on the screen, in whole pixels.

use super::view::Shape;
use tv_contract::contract;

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
#[contract(
    id = "kit.layout.width",
    promise = "A panel has one of two widths, and only folding changes it.",
    statement = r#"
        ∀ (s : core.view.Shape) (shut : Bool),
          ∃ r, core.layout.width s shut = ok r ∧ (r.val = 453 ∨ r.val = 1040) ∧
            (s = core.view.Shape.Alone ∨ s = core.view.Shape.Wide →
              ∀ other, core.layout.width s other = ok r)
    "#,
    tier = T4,
)]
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
#[contract(
    id = "kit.layout.scale",
    promise = "A panel is never drawn larger than it is, and it fits into the room if there is any.",
    statement = r#"
        ∀ (w room : Std.U32),
          ∃ a b, core.layout.scale w room = ok (a, b) ∧ 0 < b.val ∧ a.val ≤ b.val ∧
            (0 < room.val → w.val * a.val ≤ room.val * b.val)
    "#,
    tier = T4,
)]
pub fn scale(width: u32, room: u32) -> (u32, u32) {
    if width > room && room > 0 {
        (room, width)
    } else {
        (1, 1)
    }
}

/// A scroll mark: where it begins and how long it is, in pixels.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone, Copy))]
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
#[contract(
    id = "kit.layout.scroll_mark",
    promise = "A scroll mark appears if the content is more than 2 px longer than its window. It is at least 24 px long and keeps 4 px from both ends.",
    statement = r#"
        ∀ (window content scroll : Std.U32),
          content.val < 2147483648 → window.val < 2147483648 →
          ∃ r, core.layout.scroll_mark window content scroll = ok r ∧
            (r = none ↔ window.val = 0 ∨ content.val ≤ window.val + 2) ∧
            ∀ m, r = some m → 24 ≤ m.length.val ∧ 4 ≤ m.top.val ∧
              (32 ≤ window.val → m.top.val + m.length.val + 4 ≤ window.val)
    "#,
    tier = T4,
)]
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
#[contract(
    id = "kit.layout.in_view",
    promise = "After the choice of a long list has moved, its whole line can be seen.",
    statement = r#"
        ∀ (line window scroll : Std.U32),
          line.val < 2147483648 → scroll.val < 2147483648 → 40 ≤ window.val → window.val < 2147483648 →
          ∃ r, core.layout.kept_in_view line window scroll = ok r ∧
            r.val ≤ line.val ∧ line.val + 36 ≤ r.val + window.val
    "#,
    tier = T4,
)]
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
