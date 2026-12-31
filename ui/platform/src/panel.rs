//! A window that takes the keyboard and closes when something else is pressed.
//!
//! Panels and pop-overs are layer-shell windows, not GPUI pop-ups: input methods
//! do not work in those on Hyprland. The input comes from Hyprland's focus grab.
//! `ui/nested/popup.sh` reports when GPUI's own pop-ups have become usable.
//!
//! Escape is not handled here. What it does depends on what is open, and that is
//! for the interaction engine to say; it asks for [`Panel::close`].

use gpui::{
    AnyView, AnyWindowHandle, App, AppContext as _, Context, Entity, EventEmitter, Task, Window,
};

use crate::hyprland::grab::Grab;
use crate::monitors::monitors;
use crate::safety::KeyboardPermit;
use crate::surface::{Input, Spec, Surface, SurfaceEvent, fit};

/// Why a panel closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// Its owner closed it.
    Asked,
    /// Something outside was pressed.
    Outside,
    /// The compositor closed it, usually with its monitor.
    Lost,
    /// It could not be opened, or could not get the input it needs.
    Failed(String),
}

/// What a panel tells its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelEvent {
    /// It has the keyboard now. Not sent when it may not take it.
    Ready,
    /// It is gone. The last event.
    Closed(Reason),
}

/// The open panel. Dropping the entity closes it.
pub struct Panel {
    // Dropped before the window, so that the input is free first.
    grab: Option<Grab>,
    surface: Option<Entity<Surface>>,
    permit: Option<KeyboardPermit>,
    beside: Vec<AnyWindowHandle>,
    ended: Option<Task<()>>,
}

impl EventEmitter<PanelEvent> for Panel {}

impl Panel {
    /// Opens a panel that shows `content`. `spec.input` is ignored: with a
    /// permit the panel takes the keyboard; without one nothing reaches it, and
    /// it is only looked at.
    ///
    /// `beside` are windows that can be pressed without closing the panel, such
    /// as the bars; they see the press themselves.
    pub fn open(
        spec: Spec,
        permit: Option<KeyboardPermit>,
        beside: Vec<AnyWindowHandle>,
        content: impl Into<AnyView>,
        cx: &mut App,
    ) -> Entity<Self> {
        let content = content.into();
        cx.new(|cx| {
            let surface = Surface::open(prepare(spec, permit, cx), content, cx);
            cx.subscribe(&surface, |panel: &mut Self, _, event, cx| match event {
                SurfaceEvent::Opened => panel.grab_soon(cx),
                SurfaceEvent::Lost => panel.close_for(Reason::Lost, cx),
                SurfaceEvent::Failed(error) => {
                    panel.close_for(Reason::Failed(error.clone()), cx);
                }
            })
            .detach();
            Self {
                grab: None,
                surface: Some(surface),
                permit,
                beside,
                ended: None,
            }
        })
    }

    /// Whether it is still open.
    pub fn is_open(&self) -> bool {
        self.surface.is_some()
    }

    /// Whether it holds the keyboard.
    pub fn is_grabbing(&self) -> bool {
        self.grab.is_some()
    }

    /// Its window, once it is open.
    pub fn window(&self, cx: &App) -> Option<AnyWindowHandle> {
        self.surface.as_ref()?.read(cx).window()
    }

    /// Moves or resizes it. Some changes need a new window, see
    /// [`crate::surface::change`]; the content and the keyboard stay with it.
    pub fn set(&mut self, spec: Spec, cx: &mut Context<Self>) {
        if let Some(surface) = self.surface.clone() {
            let spec = prepare(spec, self.permit, cx);
            surface.update(cx, |surface, cx| {
                if crate::surface::change(surface.spec(), &spec) == crate::surface::Change::Reopen {
                    // The old window must not end the panel when it closes.
                    self.release();
                }
                surface.set(spec, cx);
            });
        }
    }

    /// Closes it.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.close_for(Reason::Asked, cx);
    }

    fn release(&mut self) {
        self.ended = None;
        self.grab = None;
    }

    fn close_for(&mut self, reason: Reason, cx: &mut Context<Self>) {
        self.release();
        if self.surface.take().is_some() {
            cx.emit(PanelEvent::Closed(reason));
            cx.notify();
        }
    }

    /// A window must have been drawn before it can get the keyboard.
    fn grab_soon(&mut self, cx: &mut Context<Self>) {
        let (Some(permit), Some(window)) = (self.permit, self.window(cx)) else {
            return;
        };
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, _| {
                window.on_next_frame(move |window, _| {
                    window.on_next_frame(move |window, cx| {
                        let _ = this.update(cx, |panel, cx| panel.grab_now(permit, window, cx));
                    });
                });
            });
        });
    }

    fn grab_now(&mut self, permit: KeyboardPermit, window: &mut Window, cx: &mut Context<Self>) {
        // Closed or reopened while waiting for the frames.
        if self.window(cx) != Some(window.window_handle()) || self.grab.is_some() {
            return;
        }
        let grabbed = Grab::begin(permit, window, cx).and_then(|(grab, ended)| {
            // First, so it is the one that gets the keyboard.
            grab.add(window)?;
            Ok((grab, ended))
        });
        let (grab, ended) = match grabbed {
            Ok(grabbed) => grabbed,
            Err(error) => {
                let error = format!("{error:#}");
                return self.close_for(Reason::Failed(error), cx);
            }
        };
        for beside in &self.beside {
            // One that is gone needs no place in the grab.
            let _ = beside.update(cx, |_, window, _| grab.add(window));
        }
        self.grab = Some(grab);
        self.ended = Some(cx.spawn(async move |this, cx| {
            if ended.await.is_ok() {
                let _ = this.update(cx, |panel, cx| panel.close_for(Reason::Outside, cx));
            }
        }));
        cx.emit(PanelEvent::Ready);
        cx.notify();
    }
}

fn prepare(mut spec: Spec, permit: Option<KeyboardPermit>, cx: &App) -> Spec {
    spec.input = permit.map_or(Input::None, Input::Keyboard);
    let monitors = monitors(cx).read(cx);
    let monitor = match spec.display {
        Some(display) => monitors.get(display),
        None => monitors.focused(),
    };
    if let Some(monitor) = monitor {
        spec.size = fit(spec.size, monitor.size, spec.margin);
    }
    spec
}

#[cfg(test)]
mod tests {
    use gpui::layer_shell::{Anchor, Layer};
    use gpui::{IntoElement, Render, TestAppContext, px, size};

    use super::*;
    use crate::surface::Margin;

    struct Content;
    impl Render for Content {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui::div()
        }
    }

    fn spec() -> Spec {
        Spec {
            namespace: "test-panel".into(),
            display: None,
            layer: Layer::Overlay,
            anchor: Anchor::BOTTOM,
            margin: Margin::default(),
            size: size(px(1040.), px(9000.)),
            reserved: None,
            // Ignored, and overridden by what the permit allows.
            input: Input::Pointer,
        }
    }

    fn open(
        permit: Option<KeyboardPermit>,
        cx: &mut TestAppContext,
    ) -> (
        Entity<Panel>,
        futures::channel::mpsc::UnboundedReceiver<PanelEvent>,
    ) {
        cx.update(crate::monitors::init_without_hyprland);
        let content = cx.new(|_| Content);
        let panel = cx.update(|cx| Panel::open(spec(), permit, Vec::new(), content, cx));
        let events = cx.events(&panel);
        cx.run_until_parked();
        (panel, events)
    }

    #[gpui::test]
    fn without_a_permit_nothing_reaches_it(cx: &mut TestAppContext) {
        let (panel, mut events) = open(None, cx);
        panel.read_with(cx, |panel, cx| {
            let surface = panel.surface.as_ref().unwrap().read(cx);
            assert_eq!(surface.spec().input, Input::None);
            // Made to fit the pretend monitor, 1080 high.
            assert_eq!(surface.spec().size, size(px(1040.), px(1080.)));
            assert!(!panel.is_grabbing());
        });
        panel.update(cx, |panel, cx| {
            panel.close(cx);
            panel.close(cx);
        });
        cx.run_until_parked();
        assert_eq!(
            events.try_recv().unwrap(),
            PanelEvent::Closed(Reason::Asked)
        );
        assert!(events.try_recv().is_err(), "closing twice is said once");
        assert!(cx.windows().is_empty());
    }

    #[gpui::test]
    fn a_window_the_compositor_closed_closes_the_panel(cx: &mut TestAppContext) {
        let (panel, mut events) = open(None, cx);
        let window = cx.windows()[0];
        cx.update(|cx| window.update(cx, |_, window, _| window.remove_window()))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(events.try_recv().unwrap(), PanelEvent::Closed(Reason::Lost));
        assert!(!panel.read_with(cx, |panel, _| panel.is_open()));
    }

    #[gpui::test]
    fn a_grab_that_cannot_be_had_closes_the_panel(cx: &mut TestAppContext) {
        // The pretend window is not a Wayland window, so the grab fails.
        let (panel, mut events) = open(Some(KeyboardPermit::for_tests()), cx);
        for window in cx.windows() {
            for _ in 0..3 {
                let _ = cx
                    .update(|cx| window.update(cx, |_, window, cx| window.simulate_next_frame(cx)));
                cx.run_until_parked();
            }
        }
        let event = events.try_recv();
        assert!(
            matches!(event, Ok(PanelEvent::Closed(Reason::Failed(_)))),
            "{event:?}"
        );
        assert!(!panel.read_with(cx, |panel, _| panel.is_open()));
    }
}
