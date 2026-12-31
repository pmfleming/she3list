//! The bar: for now a strip with one button, which opens the panel.

use gpui::{Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div, px};
use kit::Sign;
use kit::button::{Button, ButtonData, Place};
use kit::seam::{Event, Reporter};
use kit::theme::palette;
use kit::tokens::space;
use platform::monitors::Monitor;

use crate::shell;

const PANEL: u32 = 1;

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
            if matches!(event, Event::Press(_)) {
                cx.defer(move |cx| shell::toggle(Some(display), cx));
            }
        });
        let data = ButtonData {
            on: Some(shell::is_open(cx)),
            ..ButtonData::new(PANEL, Sign::Bt, "The sample panel")
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .px(space::SMALL)
            .border_t(px(1.))
            .border_color(palette(cx).hairline)
            .bg(palette(cx).card)
            .child(Button::new(data, Place::Seat, &reporter))
    }
}
