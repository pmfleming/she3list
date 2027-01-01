//! The tabs of a page.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::chip::Chip;
use crate::declare::{Component, Declared, Described, Kind, Reports, State};
use crate::icons::{Sign, sign};
use crate::reason::Reason;
use crate::seam::{Id, Part, Reporter};
use crate::theme::{TextStyled as _, palette};
use crate::tip::Tip;
use crate::tokens::{radius, size, space, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Tabs>];

/// What a tab wants to tell while another one is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tells {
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
    /// See [`Tells`].
    pub tells: Option<Tells>,
    /// Why it cannot be opened.
    pub asleep: Option<Reason>,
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

impl Component for Tabs {
    type Data = Self;
    const PURPOSE: &'static str = "The line of tabs under a page.";
    const SCENES: &'static [&'static str] = &["tabs"];

    fn describe(data: &Self) -> Described {
        let count = data.tabs.len();
        let tabs = data.tabs.iter().zip(1..).map(|(tab, at)| {
            let kind = Kind::Tab {
                name: tab.name.clone(),
                open: Some(tab.id) == data.chosen,
                at,
                of: count,
            };
            Described::new(kind)
                .asleep(tab.asleep.clone())
                .is(State::Failed, tab.tells == Some(Tells::Error))
                .is(State::Unsaved, tab.tells == Some(Tells::Unsaved))
                .reports(Reports::Press(Part::Tab(tab.id)))
        });
        Described::new(Kind::Tabs).with(tabs)
    }
}

impl RenderOnce for Tabs {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self);
        let Self {
            tabs,
            chosen,
            key,
            lit,
            reporter,
        } = self;
        let first = tabs.first().map_or(0, |tab| tab.id);
        let several = tabs.len() > 1;
        // The key leads nowhere while there is nowhere else to go.
        let leads = tabs.iter().filter(|tab| tab.asleep.is_none()).count() > 1;
        let tabs = tabs.into_iter().zip(said.parts()).map(|(tab, said)| {
            let open = Some(tab.id) == chosen;
            let asleep = tab.asleep.is_some();
            let ink = match () {
                () if tab.asleep.is_some() => colours.control_over,
                () if open => colours.on_chosen,
                () => colours.ink_soft,
            };
            let wears = tab.tells.map(|tells| {
                let place = div().absolute().right(px(-9.)).top(px(-6.));
                match tells {
                    Tells::Error => place
                        .size(px(14.))
                        .flex()
                        .justify_center()
                        .rounded_full()
                        .bg(colours.error)
                        .text(text::CHIP)
                        .line_height(px(14.))
                        .text_color(colours.on_error)
                        .child("!"),
                    Tells::Unsaved => place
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
                .children(wears);
            let pill = if open {
                pill.bg(colours.chosen)
                    .debug_selector(|| format!("open-tab-{}", tab.id))
            } else if tab.asleep.is_none() {
                pill.group_hover("tab", |style| style.bg(colours.veil))
            } else {
                pill
            };
            let tip = Tip {
                text: match &tab.asleep {
                    Some(why) => why.text().clone(),
                    None => tab.name.clone(),
                },
                key: tab.key.clone(),
            };
            let place = div()
                .id(("tab", tab.id))
                .debug_selector(|| format!("tab-{}", tab.id))
                .group("tab")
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
            said.put_on(place, Some(&reporter))
        });
        let line = div()
            .id(("tabs", first))
            .flex()
            .flex_none()
            .items_center()
            .h(size::BAND)
            .px(space::PAGE)
            .gap(px(10.))
            .border_t_1()
            .border_color(colours.hairline)
            .children(tabs)
            .children(key.filter(|_| several).map(|key| {
                div()
                    .opacity(if leads { 1. } else { 0.35 })
                    .child(Chip::new(key, colours.ink_soft).lit(lit && leads))
            }));
        said.put_on(line, None)
    }
}
