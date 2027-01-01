//! The list: headings and rows of known heights, of which only those in view are
//! built, and the fill that glides to the chosen row.

use std::ops::Range;

use gpui::{
    AnimationExt as _, App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    RenderOnce, ScrollHandle, SharedString, SpringAnimation, SpringConfig, Styled as _, Window,
    div, px,
};

use crate::declare::{Component, Declared, Described, Kind};
use crate::row::{Chosen, Heading, Row, RowData, bones};
use crate::scroll::{ScrollArea, reveal};
use crate::seam::{Id, Reporter};
use crate::theme::palette;
use crate::tokens::{motion, radius, size, space};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<List>];

/// How far outside the view rows are built, so that a scroll shows no gap.
const BEYOND: Pixels = px(200.);

/// An entry of the list.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::large_enum_variant, reason = "nearly all of them are rows")]
pub enum Item {
    /// A heading: its name and how many follow.
    Heading(SharedString, Option<SharedString>),
    /// A heading of rows that are being looked for.
    Looking(SharedString),
    /// The shape of a row that may come, counted from 0: a later one is fainter.
    Bones(u8),
    /// A row.
    Row(RowData),
}

impl Item {
    fn height(&self) -> Pixels {
        match self {
            Self::Heading(..) | Self::Looking(_) => size::HEADING,
            Self::Row(_) | Self::Bones(_) => size::ROW + size::ROW_GAP,
        }
    }
}

/// Where each item lies.
fn tops(items: &[Item]) -> Vec<Pixels> {
    let mut at = px(0.);
    let mut tops: Vec<_> = items
        .iter()
        .map(|item| {
            let top = at;
            at += item.height();
            top
        })
        .collect();
    tops.push(at);
    tops
}

/// The items that touch `from..to`.
fn in_view(tops: &[Pixels], from: Pixels, to: Pixels) -> Range<usize> {
    let count = tops.len() - 1;
    let first = tops[1..].partition_point(|bottom| *bottom <= from);
    let last = tops[..count].partition_point(|top| *top < to);
    first.min(last)..last
}

/// Scrolls `handle` just far enough to show the row `id`.
pub fn show_row(handle: &ScrollHandle, items: &[Item], id: Id) {
    let tops = tops(items);
    let is_row = |item: &Item| matches!(item, Item::Row(row) if row.id == id);
    let Some(at) = items.iter().position(is_row) else {
        return;
    };
    let seen = handle.bounds().size.height;
    if seen <= px(0.) {
        return;
    }
    // The first row of a group brings its heading along.
    let headed = at > 0 && matches!(items[at - 1], Item::Heading(..) | Item::Looking(_));
    let top = if headed { tops[at - 1] } else { tops[at] };
    let mut offset = handle.offset();
    offset.y = -reveal(top, tops[at + 1], seen, -offset.y);
    handle.set_offset(offset);
}

/// The headings and rows of a panel. Only those in view are built.
#[derive(IntoElement)]
pub struct List {
    items: Vec<Item>,
    chosen: Option<Id>,
    page_open: bool,
    marked: bool,
    aside: bool,
    ghost: bool,
    lit: bool,
    handle: ScrollHandle,
    reporter: Reporter,
}

impl List {
    /// A list that scrolls with `handle`.
    pub fn new(items: Vec<Item>, handle: &ScrollHandle, reporter: &Reporter) -> Self {
        Self {
            items,
            chosen: None,
            page_open: false,
            marked: false,
            aside: false,
            ghost: false,
            lit: false,
            handle: handle.clone(),
            reporter: reporter.clone(),
        }
    }

    /// The chosen row, and whether its page is open beside the list.
    #[must_use]
    pub fn chosen(mut self, chosen: Option<Id>, page_open: bool) -> Self {
        self.chosen = chosen;
        self.page_open = page_open;
        self
    }

    /// The marker of the keyboard is on the chosen row.
    #[must_use]
    pub fn marked(mut self, marked: bool) -> Self {
        self.marked = marked;
        self
    }

    /// The page beside the list is not about the chosen row.
    #[must_use]
    pub fn aside(mut self, aside: bool) -> Self {
        self.aside = aside;
        self
    }

    /// Only shades of rows, see [`Row::ghost`].
    #[must_use]
    pub fn ghost(mut self, ghost: bool) -> Self {
        self.ghost = ghost;
        self
    }

    /// Lights the keys on the chosen row.
    #[must_use]
    pub fn lit(mut self, lit: bool) -> Self {
        self.lit = lit;
        self
    }
}

impl Component for List {
    type Data = Self;
    const PURPOSE: &'static str = "The headings and rows of a panel.";
    const SCENES: &'static [&'static str] = &["rows", "picker", "frame"];

    fn describe(data: &Self) -> Described {
        let rows = data.items.iter().filter(|it| matches!(it, Item::Row(_)));
        let count = rows.count();
        Described::new(Kind::List { count })
    }
}

impl RenderOnce for List {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self);
        let tops = tops(&self.items);
        let total = tops[self.items.len()];
        let seen = match self.handle.bounds().size.height {
            // Not laid out yet.
            height if height <= px(0.) => window.viewport_size().height,
            height => height,
        };
        // The wheel can push the offset past either end; GPUI corrects it only after
        // this frame was built.
        let most = (total - seen).max(px(0.));
        let scrolled = (-self.handle.offset().y).clamp(px(0.), most);
        let view = in_view(&tops, scrolled - BEYOND, scrolled + seen + BEYOND);

        let row_of = |item: &Item| match item {
            Item::Row(row) => Some(row.id),
            _ => None,
        };
        let chosen = self.chosen;
        let chosen_top = (self.items.iter())
            .position(|item| chosen.is_some() && row_of(item) == chosen)
            .map(|at| tops[at]);
        // Critically damped, so it does not overshoot; settles in `glide`.
        let speed = 6. / motion::GLIDE.as_secs_f32();
        let glide = SpringConfig::new(speed * speed, 2. * speed, 1.);
        let fill = chosen_top.filter(|_| !self.aside).map(|top| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .h(size::ROW)
                .rounded(radius::CORNER)
                .bg(colours.chosen)
                .debug_selector(|| format!("chosen-row-{}", chosen.unwrap_or_default()))
                .with_spring(
                    "chosen",
                    SpringAnimation::new(glide).to(f32::from(top)),
                    |fill, top| fill.top(px(top)),
                )
        });

        let (reporter, page_open, lit) = (self.reporter, self.page_open, self.lit);
        let (marked, aside, ghost) = (self.marked, self.aside, self.ghost);
        let shown = self
            .items
            .into_iter()
            .enumerate()
            .skip(view.start)
            .take(view.len());
        let entries = shown.map(|(at, item)| {
            let place = div().absolute().left_0().right_0().top(tops[at]);
            match item {
                Item::Heading(name, count) => place.child(Heading {
                    name,
                    count,
                    busy: false,
                }),
                Item::Looking(name) => place.child(Heading {
                    name,
                    count: None,
                    busy: true,
                }),
                Item::Bones(at) => place.child(bones(at, colours)),
                Item::Row(row) => {
                    let state = match (chosen == Some(row.id), page_open) {
                        (false, _) => Chosen::No,
                        (true, _) if aside => Chosen::Aside,
                        (true, true) => Chosen::Open,
                        (true, false) => Chosen::Closed,
                    };
                    let marked = marked && state != Chosen::No;
                    let row = Row::new(row, state, &reporter).lit(lit);
                    place.child(row.marked(marked).ghost(ghost))
                }
            }
        });
        let content = div()
            .id("rows")
            .relative()
            .mx(space::ROW_GAP)
            .h(total)
            .children(fill)
            .children(entries);
        let content = said.put_on(content, None);
        ScrollArea::new("list", &self.handle, content)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::icons::Art;
    use crate::tokens::Hue;

    fn items(shape: &[bool]) -> Vec<Item> {
        let entry = |(at, heading): (usize, &bool)| match heading {
            true => Item::Heading("group".into(), None),
            false => Item::Row(RowData::new(at as Id, Art::Disk, Hue::Sand, "row")),
        };
        shape.iter().enumerate().map(entry).collect()
    }

    proptest! {
        /// Exactly the items that touch the view are built.
        #[test]
        fn only_what_is_seen_is_built(
            shape in proptest::collection::vec(any::<bool>(), 0..60),
            from in -300f32..5000., height in 1f32..900.,
        ) {
            let items = items(&shape);
            let tops = tops(&items);
            let (from, to) = (px(from), px(from + height));
            let view = in_view(&tops, from, to);
            for at in 0..items.len() {
                let touches = tops[at] < to && tops[at + 1] > from;
                prop_assert_eq!(view.contains(&at), touches, "item {}", at);
            }
        }
    }
}
