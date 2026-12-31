//! A layer-shell window that can be told what it should be.
//!
//! The protocol allows only some properties to change on an open window: its
//! size, the space it reserves and where it takes the pointer. GPUI exposes the
//! same. For everything else ([`Change::Reopen`]) the window is closed and opened
//! again. The content is an entity of the owner and survives.
//!
//! Remove `Change::Reopen` when upstream can change the layer, the anchor, the
//! margin and the keyboard mode of an open window. The canary
//! `layer_options_stay_fixed` notices.

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::{
    AnyView, AnyWindowHandle, App, AppContext as _, Bounds, Context, DisplayId, Entity,
    EventEmitter, IntoElement, Pixels, Render, Size, Window, WindowBackgroundAppearance,
    WindowBounds, WindowKind, WindowOptions, point, px,
};

use crate::safety::KeyboardPermit;

/// What reaches a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// Nothing: keys and presses go to whatever is under it.
    None,
    /// The pointer only.
    Pointer,
    /// The pointer, and the keyboard when it is given to it.
    Keyboard(KeyboardPermit),
}

/// Space between a window and the edges it is anchored to.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[expect(missing_docs, reason = "the names say it")]
pub struct Margin {
    pub top: Pixels,
    pub right: Pixels,
    pub bottom: Pixels,
    pub left: Pixels,
}

/// What a layer-shell window should be.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    /// The name Hyprland's layer rules use.
    pub namespace: String,
    /// The monitor, or the one Hyprland picks.
    pub display: Option<DisplayId>,
    /// Over or under ordinary windows.
    pub layer: Layer,
    /// The edges it hangs on. Between two opposite ones, a width or height of 0
    /// takes all the room.
    pub anchor: Anchor,
    /// See [`Margin`].
    pub margin: Margin,
    /// Its size.
    pub size: Size<Pixels>,
    /// Space other windows leave free for it.
    pub reserved: Option<Pixels>,
    /// See [`Input`].
    pub input: Input,
}

/// How to get from one [`Spec`] to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// They are the same.
    None,
    /// The open window can be changed.
    Live,
    /// It has to be closed and opened again.
    Reopen,
}

/// Decides how `old` becomes `new`.
pub fn change(old: &Spec, new: &Spec) -> Change {
    let keyboard = |spec: &Spec| matches!(spec.input, Input::Keyboard(_));
    if old == new {
        Change::None
    } else if old.namespace != new.namespace
        || old.display != new.display
        || old.layer != new.layer
        || old.anchor != new.anchor
        || old.margin != new.margin
        || keyboard(old) != keyboard(new)
        // GPUI has no way to take a reservation back.
        || (old.reserved.is_some() && new.reserved.is_none())
    {
        Change::Reopen
    } else {
        Change::Live
    }
}

/// What a [`Surface`] tells its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurfaceEvent {
    /// The window is there, for the first time or again.
    Opened,
    /// The compositor closed it, usually because the monitor went away.
    Lost,
    /// It could not be opened.
    Failed(String),
}

/// A layer-shell window. Dropping the entity closes it.
pub struct Surface {
    spec: Spec,
    content: AnyView,
    window: Option<AnyWindowHandle>,
    /// Counts openings, so that a window that arrives late is recognised.
    opening: u64,
}

impl EventEmitter<SurfaceEvent> for Surface {}

struct Root(AnyView);

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

impl Surface {
    /// Opens a window that shows `content`.
    pub fn open(spec: Spec, content: impl Into<AnyView>, cx: &mut App) -> Entity<Self> {
        let content = content.into();
        cx.new(|cx| {
            cx.on_release(|surface: &mut Self, cx| surface.close_window(cx))
                .detach();
            let this = cx.weak_entity();
            cx.on_window_closed(move |cx, id| {
                let _ = this.update(cx, |surface, cx| {
                    if surface.window.is_some_and(|it| it.window_id() == id) {
                        surface.window = None;
                        cx.emit(SurfaceEvent::Lost);
                    }
                });
            })
            .detach();
            let mut surface = Self {
                spec,
                content,
                window: None,
                opening: 0,
            };
            surface.open_window(cx);
            surface
        })
    }

    /// What it is, or is becoming.
    pub fn spec(&self) -> &Spec {
        &self.spec
    }

    /// The window, once it is open.
    pub fn window(&self) -> Option<AnyWindowHandle> {
        self.window
    }

    /// Makes it something else, in the least disturbing way there is.
    pub fn set(&mut self, spec: Spec, cx: &mut Context<Self>) -> Change {
        let change = change(&self.spec, &spec);
        self.spec = spec;
        match change {
            Change::None => {}
            Change::Reopen => {
                self.close_window(cx);
                self.open_window(cx);
            }
            Change::Live => {
                if let Some(window) = self.window {
                    let spec = self.spec.clone();
                    // Deferred: the caller may be inside this very window.
                    cx.defer(move |cx| {
                        let _ = window.update(cx, |_, window, _| {
                            window.resize(spec.size);
                            if let Some(reserved) = spec.reserved {
                                window.set_exclusive_zone(reserved);
                            }
                            set_input(window, spec.input);
                        });
                    });
                }
            }
        }
        change
    }

    fn close_window(&mut self, cx: &mut App) {
        self.opening += 1;
        if let Some(window) = self.window.take() {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    fn open_window(&mut self, cx: &mut Context<Self>) {
        self.opening += 1;
        let opening = self.opening;
        let content = self.content.clone();
        let input = self.spec.input;
        let window = cx.open_window(options(&self.spec), move |window, cx| {
            set_input(window, input);
            cx.new(|_| Root(content))
        });
        cx.spawn(async move |this, cx| {
            let result = window.await;
            let kept = this.update(cx, |surface, cx| {
                if surface.opening != opening {
                    return false;
                }
                match &result {
                    Ok(window) => {
                        surface.window = Some((*window).into());
                        // A live change may have come while it was opening.
                        let spec = surface.spec.clone();
                        cx.defer({
                            let window = *window;
                            move |cx| {
                                let _ = window.update(cx, |_, window, _| {
                                    if window.bounds().size.height != spec.size.height {
                                        window.resize(spec.size);
                                    }
                                    set_input(window, spec.input);
                                });
                            }
                        });
                        cx.emit(SurfaceEvent::Opened);
                    }
                    Err(error) => cx.emit(SurfaceEvent::Failed(format!("{error:#}"))),
                }
                true
            });
            if !kept.unwrap_or(false)
                && let Ok(window) = result
            {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
        })
        .detach();
    }
}

fn set_input(window: &Window, input: Input) {
    match input {
        Input::None => window.set_input_region(Some(&[])),
        Input::Pointer | Input::Keyboard(_) => window.set_input_region(None),
    }
}

/// The only place that builds the options of a layer-shell window, and so the
/// only place that can ask for the keyboard.
fn options(spec: &Spec) -> WindowOptions {
    let Margin {
        top,
        right,
        bottom,
        left,
    } = spec.margin;
    WindowOptions {
        titlebar: None,
        display_id: spec.display,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.), px(0.)),
            spec.size,
        ))),
        window_background: WindowBackgroundAppearance::Transparent,
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: spec.namespace.clone(),
            layer: spec.layer,
            anchor: spec.anchor,
            exclusive_zone: spec.reserved,
            exclusive_edge: None,
            margin: Some((top, right, bottom, left)),
            keyboard_interactivity: match spec.input {
                Input::None | Input::Pointer => KeyboardInteractivity::None,
                Input::Keyboard(KeyboardPermit { .. }) => KeyboardInteractivity::OnDemand,
            },
        }),
        ..Default::default()
    }
}

/// The part of `wanted` that fits on a monitor beside the margin and, for a
/// panel, beside what bars reserve.
pub fn fit(wanted: Size<Pixels>, monitor: Size<Pixels>, margin: Margin) -> Size<Pixels> {
    let least = px(1.);
    Size {
        width: wanted
            .width
            .min(monitor.width - margin.left - margin.right)
            .max(least),
        height: wanted
            .height
            .min(monitor.height - margin.top - margin.bottom)
            .max(least),
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, size};

    use super::*;

    pub(crate) fn spec() -> Spec {
        Spec {
            namespace: "test".into(),
            display: None,
            layer: Layer::Top,
            anchor: Anchor::LEFT | Anchor::BOTTOM,
            margin: Margin::default(),
            size: size(px(200.), px(100.)),
            reserved: None,
            input: Input::None,
        }
    }

    fn keyboard(spec: &Spec) -> KeyboardInteractivity {
        match options(spec).kind {
            WindowKind::LayerShell(options) => options.keyboard_interactivity,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn only_a_permit_asks_for_the_keyboard() {
        let mut spec = spec();
        assert_eq!(keyboard(&spec), KeyboardInteractivity::None);
        spec.input = Input::Pointer;
        assert_eq!(keyboard(&spec), KeyboardInteractivity::None);
        spec.input = Input::Keyboard(KeyboardPermit::for_tests());
        assert_eq!(keyboard(&spec), KeyboardInteractivity::OnDemand);
    }

    #[test]
    fn what_the_protocol_fixes_needs_a_new_window() {
        let old = spec();
        assert_eq!(change(&old, &old.clone()), Change::None);
        let live: [fn(&mut Spec); 3] = [
            |it| it.size.width = px(300.),
            |it| it.reserved = Some(px(40.)),
            |it| it.input = Input::Pointer,
        ];
        for edit in live {
            let mut new = old.clone();
            edit(&mut new);
            assert_eq!(change(&old, &new), Change::Live, "{new:?}");
        }
        let reopen: [fn(&mut Spec); 6] = [
            |it| it.namespace = "other".into(),
            |it| it.display = Some(DisplayId::new(7)),
            |it| it.layer = Layer::Overlay,
            |it| it.anchor = Anchor::TOP,
            |it| it.margin.left = px(1.),
            |it| it.input = Input::Keyboard(KeyboardPermit::for_tests()),
        ];
        for edit in reopen {
            let mut new = old.clone();
            edit(&mut new);
            assert_eq!(change(&old, &new), Change::Reopen, "{new:?}");
            assert_eq!(change(&new, &old), Change::Reopen, "{new:?}");
        }
    }

    #[test]
    fn a_panel_never_exceeds_its_monitor() {
        let margin = Margin {
            top: px(8.),
            bottom: px(56.),
            ..Default::default()
        };
        let wanted = size(px(1040.), px(815.));
        let large = size(px(1536.), px(960.));
        assert_eq!(fit(wanted, large, margin), wanted);
        let small = size(px(800.), px(600.));
        assert_eq!(fit(wanted, small, margin), size(px(800.), px(536.)));
        let none = size(px(0.), px(0.));
        assert_eq!(fit(wanted, none, margin), size(px(1.), px(1.)));
    }

    struct Content;
    impl Render for Content {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui::div()
        }
    }

    #[gpui::test]
    fn reopening_replaces_the_window_and_keeps_the_content(cx: &mut TestAppContext) {
        let content = cx.new(|_| Content);
        let surface = cx.update(|cx| Surface::open(spec(), content.clone(), cx));
        cx.run_until_parked();
        let first = surface
            .read_with(cx, |it, _| it.window())
            .expect("a window");
        assert_eq!(cx.windows().len(), 1);

        // Twice in a row, before the second window could arrive.
        surface.update(cx, |surface, cx| {
            for layer in [Layer::Overlay, Layer::Bottom] {
                let spec = Spec { layer, ..spec() };
                assert_eq!(surface.set(spec, cx), Change::Reopen);
            }
        });
        cx.run_until_parked();
        let second = surface
            .read_with(cx, |it, _| it.window())
            .expect("a window");
        assert_ne!(first, second);
        assert_eq!(cx.windows(), [second]);

        drop(surface);
        cx.update(|_| {});
        cx.run_until_parked();
        assert!(cx.windows().is_empty(), "dropping the surface closes it");
    }

    #[gpui::test]
    fn a_window_closed_by_the_compositor_is_reported(cx: &mut TestAppContext) {
        let content = cx.new(|_| Content);
        let surface = cx.update(|cx| Surface::open(spec(), content, cx));
        let mut events = cx.events(&surface);
        cx.run_until_parked();
        let window = surface.read_with(cx, |it, _| it.window()).unwrap();
        cx.update(|cx| window.update(cx, |_, window, _| window.remove_window()))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(events.try_recv().unwrap(), SurfaceEvent::Opened);
        assert_eq!(events.try_recv().unwrap(), SurfaceEvent::Lost);
        assert!(surface.read_with(cx, |it, _| it.window()).is_none());
    }
}
