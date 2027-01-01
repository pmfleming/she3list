//! A scrolling area with the design's thin mark at its right edge.

use gpui::{
    AnyElement, App, Bounds, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, RenderOnce, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window, canvas,
    div, fill, point, px, size,
};

use crate::declare::{Component, Declared, Described, Kind};
use crate::theme::palette;
use crate::tokens;

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<ScrollArea>];

/// Where the mark is along the right edge: its top and its length. `None` when
/// everything fits. The same numbers as `kit-core`'s `scroll_mark`.
pub fn mark(window: Pixels, content: Pixels, scrolled: Pixels) -> Option<(Pixels, Pixels)> {
    let track = window - tokens::size::RAIL_MARGIN * 2.;
    if content <= window || track <= px(0.) {
        return None;
    }
    let length = (track * (window / content))
        .max(tokens::size::RAIL_LEAST)
        .min(track);
    let gone = (scrolled / (content - window)).clamp(0., 1.);
    Some((tokens::size::RAIL_MARGIN + (track - length) * gone, length))
}

/// How far to scroll so that `top..bottom` is seen, starting from `scrolled`.
pub fn reveal(top: Pixels, bottom: Pixels, window: Pixels, scrolled: Pixels) -> Pixels {
    if top < scrolled || bottom - top > window {
        top
    } else if bottom > scrolled + window {
        bottom - window
    } else {
        scrolled
    }
}

/// Scrolls its content up and down. The owner keeps the [`ScrollHandle`], so the
/// place survives redrawing and keys can move it.
#[derive(IntoElement)]
pub struct ScrollArea {
    id: ElementId,
    handle: ScrollHandle,
    content: AnyElement,
}

impl ScrollArea {
    /// Fills the space its parent gives it.
    pub fn new(id: impl Into<ElementId>, handle: &ScrollHandle, content: impl IntoElement) -> Self {
        Self {
            id: id.into(),
            handle: handle.clone(),
            content: content.into_any_element(),
        }
    }
}

impl Component for ScrollArea {
    type Data = Self;
    const PURPOSE: &'static str = "Scrolls its content up and down.";
    const SCENES: &'static [&'static str] = &["scroll"];

    fn describe(_: &Self) -> Described {
        Described::new(Kind::Holder)
    }
}

impl RenderOnce for ScrollArea {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let colour = palette(cx).outline.opacity(0.75);
        let handle = self.handle.clone();
        said.put_plain(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    div()
                        .id(self.id)
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.handle)
                        .child(self.content),
                )
                .child(
                    // Read while painting, when this frame's sizes are known.
                    canvas(
                        |_, _, _| {},
                        move |bounds, (), window, _| {
                            let seen = handle.bounds().size.height;
                            let content = seen + handle.max_offset().y;
                            if let Some((top, length)) = mark(seen, content, -handle.offset().y) {
                                let at = bounds.origin + point(px(0.), top);
                                let rail = Bounds::new(at, size(tokens::size::RAIL, length));
                                window.paint_quad(
                                    fill(rail, colour).corner_radii(tokens::size::RAIL / 2.),
                                );
                            }
                        },
                    )
                    .absolute()
                    .right(px(2.))
                    .top_0()
                    .h_full()
                    .w(tokens::size::RAIL),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn no_mark_when_everything_fits() {
        assert_eq!(mark(px(100.), px(100.), px(0.)), None);
        assert_eq!(mark(px(6.), px(100.), px(0.)), None);
    }

    proptest! {
        #[test]
        fn the_mark_stays_on_the_track(
            window in 40f32..900., more in 0.5f32..20000., part in -0.5f32..1.5,
        ) {
            let (top, length) = mark(px(window), px(window + more), px(more * part)).unwrap();
            prop_assert!(top >= px(4.) && length >= px(23.99).min(px(window - 8.)));
            prop_assert!(top + length <= px(window - 4. + 0.01));
        }

        #[test]
        fn revealing_shows_what_fits(
            top in 0f32..5000., height in 1f32..300., window in 300f32..900., scrolled in 0f32..5000.,
        ) {
            let to = reveal(px(top), px(top + height), px(window), px(scrolled));
            prop_assert!(to <= px(top) && px(top + height) <= to + px(window + 0.01));
            // Already in view: nothing moves.
            prop_assert_eq!(reveal(px(top), px(top + height), px(window), to), to);
        }
    }
}
