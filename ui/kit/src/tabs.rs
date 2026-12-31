//! The tabs of a page.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::chip::Chip;
use crate::icons::{Sign, sign};
use crate::seam::{Id, Part, Reporter};
use crate::theme::{TextStyled as _, palette};
use crate::tip::Tip;
use crate::tokens::{radius, size, space, text};

/// What a tab wants to tell while another one is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// Something in it failed.
    Error,
    /// Something in it is not saved.
    Unsaved,
}

/// One tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabData {
    /// Reported as [`Part::Tab`].
    pub id: Id,
    /// Its sign.
    pub sign: Sign,
    /// Its name.
    pub name: SharedString,
    /// A key that opens it.
    pub key: Option<SharedString>,
    /// See [`Mark`].
    pub mark: Option<Mark>,
    /// Why it cannot be opened.
    pub asleep: Option<SharedString>,
}

/// The line of tabs under a page.
#[derive(IntoElement)]
pub struct Tabs {
    tabs: Vec<TabData>,
    chosen: Option<Id>,
    key: Option<SharedString>,
    lit: bool,
    reporter: Reporter,
}

impl Tabs {
    /// The tabs, with `chosen` open.
    pub fn new(tabs: Vec<TabData>, chosen: Option<Id>, reporter: &Reporter) -> Self {
        Self {
            tabs,
            chosen,
            key: None,
            lit: false,
            reporter: reporter.clone(),
        }
    }

    /// The key that goes to the next tab, at the right end.
    #[must_use]
    pub fn key(mut self, key: impl Into<SharedString>, lit: bool) -> Self {
        self.key = Some(key.into());
        self.lit = lit;
        self
    }
}

impl RenderOnce for Tabs {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let Self {
            tabs,
            chosen,
            key,
            lit,
            reporter,
        } = self;
        let count = tabs.len();
        // The key leads nowhere while there is nowhere else to go.
        let leads = tabs.iter().filter(|tab| tab.asleep.is_none()).count() > 1;
        let tabs = tabs.into_iter().enumerate().map(|(at, tab)| {
            let open = Some(tab.id) == chosen;
            let asleep = tab.asleep.is_some();
            let ink = match () {
                () if tab.asleep.is_some() => colours.control_over,
                () if open => colours.on_chosen,
                () => colours.ink_soft,
            };
            let mark = tab.mark.map(|mark| {
                let place = div().absolute().right(px(-9.)).top(px(-6.));
                match mark {
                    Mark::Error => place
                        .size(px(14.))
                        .flex()
                        .justify_center()
                        .rounded_full()
                        .bg(colours.error)
                        .text(text::CHIP)
                        .line_height(px(14.))
                        .text_color(colours.on_error)
                        .child("!"),
                    Mark::Unsaved => place
                        .size(px(11.))
                        .rounded_full()
                        .border_2()
                        .border_color(colours.warn),
                }
            });
            let pill = div()
                .px(space::GAP * 2.)
                .py(space::SMALL)
                .rounded(radius::CORNER)
                .child(div().child(sign(tab.sign, size::SIGN_BUTTON, ink)))
                .relative()
                .children(mark);
            let pill = if open {
                pill.bg(colours.chosen)
                    .debug_selector(|| format!("open-tab-{}", tab.id))
            } else if tab.asleep.is_none() {
                pill.group_hover("tab", |style| style.bg(colours.veil))
            } else {
                pill
            };
            let tip = Tip {
                text: tab.asleep.unwrap_or_else(|| tab.name.clone()),
                key: tab.key.clone(),
            };
            let place = div()
                .id(("tab", tab.id))
                .debug_selector(|| format!("tab-{}", tab.id))
                .group("tab")
                .role(Role::Tab)
                .aria_label(tab.name)
                .aria_selected(open)
                .aria_position_in_set(at + 1)
                .aria_size_of_set(count)
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .gap(px(7.))
                .tooltip(tip.build())
                .child(pill)
                .children(tab.key.map(|key| {
                    div()
                        .opacity(if asleep { 0.35 } else { 1. })
                        .child(Chip::new(key, colours.ink_soft))
                }));
            reporter.attach(place, Part::Tab(tab.id))
        });
        div()
            .id("tabs")
            .role(Role::TabList)
            .flex()
            .flex_none()
            .items_center()
            .h(size::BAND)
            .px(space::PAGE)
            .gap(px(10.))
            .border_t_1()
            .border_color(colours.hairline)
            .children(tabs)
            .children(key.filter(|_| count > 1).map(|key| {
                div()
                    .opacity(if leads { 1. } else { 0.35 })
                    .child(Chip::new(key, colours.ink_soft).lit(lit && leads))
            }))
    }
}
