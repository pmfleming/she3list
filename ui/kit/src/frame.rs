//! The shell of a panel: a list with its status line, beside it a page with its
//! tabs. When the page is folded away, or there is no room for it, the list
//! stands alone.

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce,
    Rgba, Styled as _, Window, div, px,
};

use crate::behind::Behind;
use crate::declare::{Component, Declared, Described, Kind};
use crate::status::{Status, StatusData};
use crate::tabs::Tabs;
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{radius, size, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Frame>];

/// The least room a page needs beside the list.
const PAGE_LEAST: Pixels = px(400.);

/// How wide the panel's window should be.
pub fn width(page: bool) -> Pixels {
    if page {
        size::PANEL_WIDTH
    } else {
        size::LIST_WIDTH
    }
}

/// Whether a window of this width has room for a page beside the list.
pub fn has_room(width: Pixels) -> bool {
    width >= size::LIST_WIDTH + PAGE_LEAST
}

/// The page beside the list.
struct Page {
    content: AnyElement,
    tabs: Option<Tabs>,
}

/// The shell of a panel: a list with its status line, beside it a page with its tabs. It
/// fills the window it is in.
#[derive(IntoElement)]
pub struct Frame {
    list: Option<(AnyElement, AnyElement)>,
    status: StatusData,
    page: Option<Page>,
    over: Option<AnyElement>,
}

impl Frame {
    /// `head` stands over the list, `status` under it.
    pub fn new(head: impl IntoElement, list: impl IntoElement, status: StatusData) -> Self {
        Self {
            list: Some((head.into_any_element(), list.into_any_element())),
            status,
            page: None,
            over: None,
        }
    }

    /// A panel without a list: only `content`, with `status` under it.
    pub fn alone(content: impl IntoElement, status: StatusData) -> Self {
        let page = Page {
            content: content.into_any_element(),
            tabs: None,
        };
        Self {
            list: None,
            status,
            page: Some(page),
            over: None,
        }
    }

    /// The page. Leave it out while it is folded away. It is not drawn when the
    /// window is too narrow, see [`has_room`].
    #[must_use]
    pub fn page(mut self, content: impl IntoElement, tabs: Option<Tabs>) -> Self {
        self.page = Some(Page {
            content: content.into_any_element(),
            tabs,
        });
        self
    }

    /// Something laid over everything, such as a question. Behind it nothing can
    /// be pressed, and assistive technology is not told of it. The status line stays in the light: it says what the question
    /// means.
    #[must_use]
    pub fn over(mut self, over: impl IntoElement) -> Self {
        self.over = Some(over.into_any_element());
        self
    }
}

/// The shade of a question: over everything but the status line, which is `width`
/// wide at the lower left, or as wide as the panel.
fn shade(corner: Pixels, width: Option<Pixels>, colour: Rgba) -> impl IntoElement {
    let above = div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom(size::BAND)
        .rounded_t(corner)
        .bg(colour);
    let beside = width.map(|width| {
        div()
            .absolute()
            .bottom_0()
            .right_0()
            .left(width)
            .h(size::BAND)
            .rounded_br(corner)
            .bg(colour)
    });
    div().absolute().inset_0().child(above).children(beside)
}

impl Component for Frame {
    type Data = Self;
    const PURPOSE: &'static str =
        "The shell of a panel: a list with its status line, beside it a page with its tabs.";
    const SCENES: &'static [&'static str] = &[
        "frame",
        "frame-folded",
        "frame-narrow",
        "frame-lit",
        "frame-over",
        "frame-empty",
    ];

    fn describe(_: &Self) -> Described {
        Described::new(Kind::Panel)
    }
}

impl RenderOnce for Frame {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self);
        let corner = radius::CORNER - px(1.);
        let mut status = Some(self.status);
        let mut page = self.page;
        let asks = self.over.is_some();
        let under = |element: AnyElement| match asks {
            true => Behind::new(element).into_any_element(),
            false => element,
        };
        let list = match self.list {
            Some((head, list)) => {
                let (head, list) = (under(head), under(list));
                page = page.filter(|_| has_room(window.viewport_size().width));
                let status = status.take().map(Status::new);
                let alone = page.is_none();
                let column = div().flex().flex_col().h_full().min_h_0();
                let column = column
                    .child(head)
                    .child(list)
                    .children(status.map(|status| status.rounded_right(alone)));
                Some(if alone {
                    column.flex_1().min_w_0()
                } else {
                    column.flex_none().w(size::LIST_WIDTH - px(2.))
                })
            }
            None => None,
        };
        let beside = list.is_some();
        // Where the status line is, for the shade of a question.
        let status_width = if beside && page.is_some() {
            Some(size::LIST_WIDTH - px(2.))
        } else {
            None
        };
        let shell = div()
            .id("frame")
            .relative()
            .flex()
            .size_full()
            .text(text::TEXT)
            .text_color(colours.ink)
            .rounded(radius::CORNER)
            .border_1()
            .border_color(colours.frame)
            .bg(colours.window)
            .children(list)
            .children(page.map(|page| {
                let place = div();
                let place = if beside {
                    place.border_l_1().border_color(colours.hairline)
                } else {
                    place
                };
                place
                    .debug_selector(|| "page".into())
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .child(under(page.content)),
                    )
                    .children(page.tabs.map(|tabs| under(tabs.into_any_element())))
                    .children(status.map(|status| Status::new(status).rounded_right(true)))
            }))
            .children(self.over.map(|over| {
                div()
                    .id("over")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(shade(corner, status_width, colours.scrim))
                    .child(over)
            }));
        said.put_on(shell, None)
    }
}
