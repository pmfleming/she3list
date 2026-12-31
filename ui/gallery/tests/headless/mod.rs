//! GPUI without a compositor: the real text system and the real renderer.

#![allow(dead_code, reason = "each test program uses a part of it")]

use std::sync::Arc;
use std::time::Duration;

use gallery::{Scene, Step};
use gpui::{
    AnyView, AppContext as _, Capslock, Context, HeadlessAppContext, IntoElement, Modifiers,
    ModifiersChangedEvent, MouseMoveEvent, PlatformInput, Render, Window, point, px,
};
use image::RgbaImage;

struct Root(AnyView);

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

/// An application that can draw into memory, without the kit.
pub fn plain() -> HeadlessAppContext {
    let text = gpui_platform::current_platform(true).text_system();
    HeadlessAppContext::with_platform(
        text,
        Arc::new(kit::assets::Assets),
        gpui_platform::current_headless_renderer,
    )
}

/// The same with the kit's font.
pub fn context() -> HeadlessAppContext {
    let mut cx = plain();
    cx.update(|cx| {
        kit::init(cx).expect("the font");
        // Pictures must not depend on the time.
        cx.set_reduce_motion(true);
    });
    cx
}

/// The picture of a scene at scale 1.
pub fn draw(scene: &Scene) -> RgbaImage {
    let mut cx = context();
    let build = scene.build.clone();
    let window = cx
        .open_window(scene.size, |window, cx| {
            let view = build(window, cx);
            cx.new(|_| Root(view))
        })
        .expect("a window");
    cx.simulate_window_scale_factor_change(window.into(), 1.);
    // Pictures load and scroll areas learn their size within a few frames.
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, _| window.refresh())
            .unwrap();
    }
    for step in &scene.steps {
        cx.update_window(window.into(), |_, window, cx| match *step {
            Step::Alt => {
                let event = ModifiersChangedEvent {
                    modifiers: Modifiers::alt(),
                    capslock: Capslock::default(),
                };
                window.dispatch_event(PlatformInput::ModifiersChanged(event), cx);
            }
            Step::Point(x, y) => {
                let event = MouseMoveEvent {
                    position: point(px(x), px(y)),
                    pressed_button: None,
                    modifiers: window.modifiers(),
                };
                window.dispatch_event(PlatformInput::MouseMove(event), cx);
            }
        })
        .unwrap();
        cx.advance_clock(Duration::from_millis(700));
        cx.run_until_parked();
    }
    cx.run_until_parked();
    cx.capture_screenshot(window.into()).expect("a picture")
}
