//! A scene in a window that a test can ask.

use gallery::Scene;
use gpui::{AnyView, Context, IntoElement, Render, TestAppContext, VisualTestContext, Window};
use kit::drawn;

struct Root(AnyView);

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

/// Opens the scene in an application of its own, and writes down what is drawn.
pub fn open(scene: &Scene) -> VisualTestContext {
    drawn::watch();
    let mut app = TestAppContext::single();
    app.update(|cx| {
        kit::init(cx).expect("the font");
        cx.set_reduce_motion(true);
    });
    let build = scene.build.clone();
    let window = app.open_window(scene.size, |window, cx| Root(build(window, cx)));
    app.run_until_parked();
    VisualTestContext::from_window(window.into(), &app)
}
