//! The shell of a panel: a list with its status line, beside it a page with its
//! tabs. When the page is folded away, or there is no room for it, the list
//! stands alone.

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce,
    Role, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::status::{Status, StatusData};
use crate::tabs::Tabs;
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{radius, size, text};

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

/// The shell. It fills the window it is in.
#[derive(IntoElement)]
pub struct Frame {
    head: AnyElement,
    list: AnyElement,
    status: StatusData,
    page: Option<Page>,
    over: Option<AnyElement>,
}

impl Frame {
    /// `head` stands over the list, `status` under it.
    pub fn new(head: impl IntoElement, list: impl IntoElement, status: StatusData) -> Self {
        Self {
            head: head.into_any_element(),
            list: list.into_any_element(),
            status,
            page: None,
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
    /// be pressed.
    #[must_use]
    pub fn over(mut self, over: impl IntoElement) -> Self {
        self.over = Some(over.into_any_element());
        self
    }
}

impl RenderOnce for Frame {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let page = self.page.filter(|_| has_room(window.viewport_size().width));
        let alone = page.is_none();
        let corner = radius::CORNER - px(1.);
        let column = div().flex().flex_col().h_full().min_h_0();
        let list = column
            .child(self.head)
            .child(self.list)
            .child(Status::new(self.status).rounded_right(alone));
        let list = if alone {
            list.flex_1().min_w_0()
        } else {
            list.flex_none().w(size::LIST_WIDTH - px(2.))
        };
        div()
            .id("frame")
            .role(Role::Group)
            .relative()
            .flex()
            .size_full()
            .text(text::TEXT)
            .text_color(colours.ink)
            .rounded(radius::CORNER)
            .border_1()
            .border_color(colours.frame)
            .bg(colours.window)
            .child(list)
            .children(page.map(|page| {
                div()
                    .debug_selector(|| "page".into())
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .min_h_0()
                    .border_l_1()
                    .border_color(colours.hairline)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .child(page.content),
                    )
                    .children(page.tabs)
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
                    .rounded(corner)
                    .bg(colours.scrim)
                    .child(over)
            }))
    }
}
