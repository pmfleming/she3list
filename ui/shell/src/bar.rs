//! The bar: for now a strip with a button for every panel.

use gpui::{Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div, px};
use kit::button::{Button, ButtonData, Place};
use kit::seam::{Event, Part, Reporter};
use kit::theme::palette;
use kit::tokens::space;
use platform::monitors::Monitor;

use crate::shell;

/// One monitor's bar.
pub struct Bar {
    monitor: Monitor,
}

impl Bar {
    pub fn new(monitor: &Monitor) -> Self {
        let monitor = monitor.clone();
        Self { monitor }
    }
}

impl Render for Bar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let display = self.monitor.display;
        let reporter = Reporter::new(move |event, _, cx| {
            if let Event::Press(Part::Command(which)) = event {
                cx.defer(move |cx| shell::toggle(which as usize, Some(display), cx));
            }
        });
        let buttons = shell::panels(cx).into_iter().zip(0..);
        let buttons = buttons.map(|((about, open), which)| {
            let data = ButtonData {
                on: Some(open),
                ..ButtonData::new(which, about.sign, about.button)
            };
            Button::new(data, Place::Seat, &reporter)
        });
        div()
            .size_full()
            .flex()
            .items_center()
            .px(space::SMALL)
            .gap(space::SMALL)
            .border_t(px(1.))
            .border_color(palette(cx).hairline)
            .bg(palette(cx).card)
            .children(buttons)
    }
}
