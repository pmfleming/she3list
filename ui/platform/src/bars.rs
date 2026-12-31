//! A bar on every monitor.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::layer_shell::{Anchor, Layer};
use gpui::{
    AnyView, AnyWindowHandle, App, AppContext as _, Context, DisplayId, Entity, EventEmitter,
    Pixels, SharedString, px, size,
};

use crate::monitors::{Monitor, monitors};
use crate::surface::{Input, Margin, Spec, Surface, SurfaceEvent};

/// Where the bars are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(missing_docs, reason = "the names say it")]
pub enum Edge {
    Top,
    Bottom,
}

/// What every bar is like.
#[derive(Debug, Clone, PartialEq)]
pub struct BarSpec {
    /// The name Hyprland's layer rules use.
    pub namespace: String,
    /// The edge they hang on.
    pub edge: Edge,
    /// Their height.
    pub height: Pixels,
    /// Whether other windows leave their space free. Off while another shell is
    /// running, or the windows would move.
    pub reserves: bool,
    /// Whether they take the pointer. They never take the keyboard.
    pub pointer: bool,
}

/// Something about the bars changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BarsEvent {
    /// A bar is on the screen.
    Opened(DisplayId),
    /// A bar is gone, with its monitor.
    Closed(DisplayId),
}

type Build = Rc<dyn Fn(&Monitor, &mut App) -> AnyView>;

/// The bars. Keep the entity; dropping it closes them.
pub struct Bars {
    spec: BarSpec,
    build: Build,
    open: HashMap<DisplayId, Entity<Surface>>,
}

impl EventEmitter<BarsEvent> for Bars {}

impl Bars {
    /// Opens a bar on every monitor, now and whenever one is plugged in. `build`
    /// makes the content of one bar.
    pub fn open(
        spec: BarSpec,
        build: impl Fn(&Monitor, &mut App) -> AnyView + 'static,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            cx.observe(&monitors(cx), |bars: &mut Self, _, cx| bars.follow(cx))
                .detach();
            let mut bars = Self {
                spec,
                build: Rc::new(build),
                open: HashMap::new(),
            };
            bars.follow(cx);
            bars
        })
    }

    /// The window of the bar on a monitor, once it is open.
    pub fn window(&self, display: DisplayId, cx: &App) -> Option<AnyWindowHandle> {
        self.open.get(&display)?.read(cx).window()
    }

    /// The windows of all bars.
    pub fn windows(&self, cx: &App) -> Vec<AnyWindowHandle> {
        let open = self.open.values();
        open.filter_map(|bar| bar.read(cx).window()).collect()
    }

    /// The names of the monitors that have a bar on the screen.
    pub fn shown_on(&self, cx: &App) -> Vec<SharedString> {
        let monitors = monitors(cx);
        let list = monitors.read(cx).list().iter();
        let shown = list.filter(|it| self.window(it.display, cx).is_some());
        shown.map(|it| it.name.clone()).collect()
    }

    /// Changes all bars.
    pub fn set(&mut self, spec: BarSpec, cx: &mut Context<Self>) {
        self.spec = spec;
        for (display, bar) in &self.open {
            let spec = layer(&self.spec, *display);
            bar.update(cx, |bar, cx| bar.set(spec, cx));
        }
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let list = monitors(cx).read(cx).list().to_vec();
        let here = |display: &DisplayId| list.iter().any(|it| it.display == *display);
        let gone: Vec<_> = self.open.keys().filter(|it| !here(it)).copied().collect();
        for display in gone {
            self.open.remove(&display);
            cx.emit(BarsEvent::Closed(display));
        }
        for monitor in list {
            let display = monitor.display;
            if self.open.contains_key(&display) {
                continue;
            }
            let content = (self.build.clone())(&monitor, cx);
            let bar = Surface::open(layer(&self.spec, display), content, cx);
            cx.subscribe(&bar, move |bars, _, event, cx| match event {
                SurfaceEvent::Opened => cx.emit(BarsEvent::Opened(display)),
                SurfaceEvent::Lost => {
                    // The compositor closes the window before GPUI hears that the
                    // monitor is gone. If it is not gone, the bar comes back.
                    if bars.open.remove(&display).is_some() {
                        cx.emit(BarsEvent::Closed(display));
                    }
                    let this = cx.weak_entity();
                    cx.defer(move |cx| {
                        let _ = this.update(cx, |bars, cx| {
                            if cx.displays().iter().any(|it| it.id() == display) {
                                bars.follow(cx);
                            }
                        });
                    });
                }
                SurfaceEvent::Failed(error) => log::error!("a bar did not open: {error}"),
            })
            .detach();
            self.open.insert(display, bar);
        }
    }
}

fn layer(spec: &BarSpec, display: DisplayId) -> Spec {
    let edge = match spec.edge {
        Edge::Top => Anchor::TOP,
        Edge::Bottom => Anchor::BOTTOM,
    };
    Spec {
        namespace: spec.namespace.clone(),
        display: Some(display),
        layer: Layer::Top,
        anchor: edge | Anchor::LEFT | Anchor::RIGHT,
        margin: Margin::default(),
        // Width 0 takes all the room between the two sides.
        size: size(px(0.), spec.height),
        reserved: spec.reserves.then_some(spec.height),
        input: if spec.pointer {
            Input::Pointer
        } else {
            Input::None
        },
    }
}

#[cfg(test)]
mod tests {
    use gpui::{IntoElement, Render, TestAppContext, Window};

    use super::*;

    struct Content;
    impl Render for Content {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui::div()
        }
    }

    fn spec() -> BarSpec {
        BarSpec {
            namespace: "test-bar".into(),
            edge: Edge::Bottom,
            height: px(48.),
            reserves: false,
            pointer: true,
        }
    }

    #[gpui::test]
    fn bars_follow_the_monitors(cx: &mut TestAppContext) {
        // The pretend platform has one display. Its Hyprland is not asked:
        // bridge and IPC stay unused.
        cx.update(|cx| {
            crate::monitors::init_without_hyprland(cx);
        });
        let bars = cx.update(|cx| Bars::open(spec(), |_, cx| cx.new(|_| Content).into(), cx));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);

        let second = DisplayId::new(40);
        cx.simulate_display_added(second, None);
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 2);
        assert!(bars.read_with(cx, |bars, cx| bars.window(second, cx).is_some()));

        cx.simulate_display_removed(second);
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        assert!(bars.read_with(cx, |bars, cx| bars.window(second, cx).is_none()));

        // A bar the compositor closed for no visible reason comes back.
        let window = cx.windows()[0];
        cx.update(|cx| window.update(cx, |_, window, _| window.remove_window()))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        assert_ne!(cx.windows()[0], window);

        drop(bars);
        cx.update(|_| {});
        cx.run_until_parked();
        assert!(cx.windows().is_empty());
    }
}
