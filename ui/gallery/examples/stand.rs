//! The test stand: bars and a panel built from the real platform layer and kit,
//! with a socket through which the scripts in `ui/nested` ask what happened.
//!
//! ```text
//! stand run              bars on every monitor
//! stand run --popup      also GPUI's own pop-up, for a canary
//! stand status           field: value, one per line
//! stand open|close|toggle|popup
//! stand layer bottom|top|overlay
//! stand size 453 400
//! stand secret|search   move the focus
//! stand quit
//! ```
//!
//! The panel takes the keyboard only with `SHE3LIST_KEYBOARD=take`, like
//! everything built on the platform layer.

use std::io::{Read as _, Write as _};
use std::path::PathBuf;

use anyhow::{Context as _, Result};
use async_net::unix::UnixListener;
use futures::channel::mpsc::Sender;
use futures::channel::oneshot;
use futures::io::BufReader;
use futures::{AsyncBufReadExt as _, AsyncWriteExt as _, SinkExt as _, StreamExt as _};
use gallery::demo::Demo;
use gpui::layer_shell::{Anchor, Layer};
use gpui::popup::{PopupAnchor, PopupConstraintAdjustment, PopupGravity, PopupOptions};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, Focusable as _, Global,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ParentElement as _,
    QuitMode, Render, Size, Styled as _, Task, Window, WindowBounds, WindowKind, WindowOptions,
    div, point, px, size,
};
use kit::text_field::TextField;
use platform::bars::{BarSpec, Bars, Edge};
use platform::events::listen;
use platform::monitors::monitors;
use platform::panel::{Panel, PanelEvent};
use platform::safety::KeyboardPermit;
use platform::shortcuts::{Shortcut, ShortcutEvent, Shortcuts};
use platform::surface::{Input, Margin, Spec};

struct Stand {
    bars: Option<Entity<Bars>>,
    panel: Option<Entity<Panel>>,
    demo: Entity<Demo>,
    spec: Spec,
    popup: Option<AnyWindowHandle>,
    popup_field: Entity<TextField>,
    shortcuts: Result<Shortcuts, String>,
    pressed: usize,
    bar_presses: usize,
    last: String,
    names: Option<usize>,
    owners: usize,
    _tasks: Vec<Task<()>>,
}

struct TheStand(Entity<Stand>);
impl Global for TheStand {}

fn stand(cx: &App) -> Entity<Stand> {
    cx.global::<TheStand>().0.clone()
}

struct Bar;

impl Render for Bar {
    #[expect(
        clippy::disallowed_methods,
        reason = "a bar of another program, not of the kit"
    )]
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colours = kit::theme::palette(cx);
        div()
            .size_full()
            .flex()
            .items_center()
            .px(px(8.))
            .bg(colours.card)
            .child(
                div()
                    .px(px(16.))
                    .py(px(8.))
                    .bg(colours.accent)
                    .text_color(colours.on_accent)
                    .child("Panel")
                    // On the press, not the click: GPUI's own pop-up needs a
                    // button that is still down.
                    .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, window, cx| {
                        let bar = window.window_handle();
                        cx.defer(move |cx| {
                            stand(cx).update(cx, |stand, _| stand.bar_presses += 1);
                            if stand(cx).read(cx).popup.is_some() || popup_wanted() {
                                popup(bar, cx);
                            } else {
                                toggle(cx);
                            }
                        });
                    }),
            )
    }
}

fn popup_wanted() -> bool {
    std::env::args().any(|it| it == "--popup")
}

struct Holder(Entity<TextField>);

impl Render for Holder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p(px(12.))
            .bg(kit::theme::palette(cx).control)
            .child(self.0.clone())
    }
}

/// GPUI's own pop-up on the bar, to see whether it has become usable.
fn popup(bar: AnyWindowHandle, cx: &mut App) {
    if KeyboardPermit::from_environment().is_none() {
        return;
    }
    if let Some(open) = stand(cx).update(cx, |stand, _| stand.popup.take()) {
        let closed = open.update(cx, |_, window, _| window.remove_window());
        if closed.is_ok() {
            return;
        }
    }
    let field = stand(cx).read(cx).popup_field.clone();
    let options = WindowOptions {
        titlebar: None,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.), px(0.)),
            size(px(300.), px(60.)),
        ))),
        kind: WindowKind::AnchoredPopup(PopupOptions {
            parent: bar,
            anchor_rect: Bounds::new(point(px(8.), px(0.)), size(px(80.), px(40.))),
            anchor: PopupAnchor::TopLeft,
            gravity: PopupGravity::TopRight,
            constraint_adjustment: PopupConstraintAdjustment::default(),
            offset: point(px(0.), px(0.)),
            grab: true,
        }),
        ..Default::default()
    };
    let opening = cx.open_window(options, move |window, cx| {
        let focus = field.focus_handle(cx);
        window.focus(&focus, cx);
        cx.new(|_| Holder(field))
    });
    cx.spawn(async move |cx| {
        let window = opening.await;
        cx.update(|cx| {
            stand(cx).update(cx, |stand, _| stand.popup = window.ok().map(Into::into));
        });
    })
    .detach();
}

fn is_open(cx: &App) -> bool {
    let stand = stand(cx).read(cx);
    stand.panel.as_ref().is_some_and(|it| it.read(cx).is_open())
}

fn toggle(cx: &mut App) {
    if is_open(cx) { close(cx) } else { open(cx) }
}

fn close(cx: &mut App) {
    if let Some(panel) = stand(cx).read(cx).panel.clone() {
        panel.update(cx, |panel, cx| panel.close(cx));
    }
}

fn open(cx: &mut App) {
    if is_open(cx) {
        return;
    }
    let entity = stand(cx);
    let (demo, spec, bars) = {
        let stand = entity.read(cx);
        let bars = stand.bars.as_ref().map(|it| it.read(cx).windows(cx));
        (stand.demo.clone(), stand.spec.clone(), bars)
    };
    let permit = KeyboardPermit::from_environment();
    let panel = Panel::open(spec, permit, bars.unwrap_or_default(), demo.clone(), cx);
    cx.subscribe(&panel, move |panel, event, cx| {
        match event {
            // The seam: the owner of the interaction rules says where typing goes.
            PanelEvent::Ready => {
                if let Some(window) = panel.read(cx).window(cx) {
                    let search = demo.read(cx).search().focus_handle(cx);
                    cx.defer(move |cx| {
                        let _ = window.update(cx, |_, window, cx| window.focus(&search, cx));
                    });
                }
            }
            PanelEvent::Closed(_) => {}
        }
        let last = format!("{event:?}");
        stand(cx).update(cx, |stand, _| stand.last = last);
    })
    .detach();
    entity.update(cx, |stand, _| stand.panel = Some(panel));
}

fn change(edit: impl FnOnce(&mut Spec), cx: &mut App) {
    stand(cx).update(cx, |stand, cx| {
        edit(&mut stand.spec);
        let spec = stand.spec.clone();
        if let Some(panel) = &stand.panel {
            panel.update(cx, |panel, cx| panel.set(spec, cx));
        }
    });
}

/// Puts the focus into the secret field, which is on the page, or back into the
/// search.
fn focus(secret: bool, cx: &mut App) {
    let demo = stand(cx).read(cx).demo.clone();
    demo.update(cx, |demo, cx| {
        demo.folded = !secret;
        cx.notify();
    });
    let stand = stand(cx).read(cx);
    let demo = stand.demo.read(cx);
    let field = if secret { demo.code() } else { demo.search() };
    let focus = field.focus_handle(cx);
    let window = stand.panel.as_ref().and_then(|it| it.read(cx).window(cx));
    if let Some(window) = window {
        let _ = window.update(cx, |_, window, cx| window.focus(&focus, cx));
    }
}

fn status(cx: &App) -> String {
    let stand = stand(cx).read(cx);
    let demo = stand.demo.read(cx);
    let field = |field: &Entity<TextField>| {
        let field = field.read(cx);
        let buffer = field.buffer();
        let part = |range: std::ops::Range<usize>| buffer.text()[range].to_owned();
        let marked = buffer.marked().map(part);
        let selected = part(buffer.selection());
        format!(
            "{:?} selected {selected:?} composing {marked:?}",
            field.text()
        )
    };
    let bars = stand.bars.as_ref().unwrap().read(cx);
    let mut shown: Vec<String> = bars.shown_on(cx).iter().map(ToString::to_string).collect();
    shown.sort();
    let monitor = monitors(cx).read(cx).focused().cloned();
    let monitor = monitor.map_or("none".into(), |it| {
        let Size { width, height } = it.size;
        format!("{} {}x{}", it.name, f32::from(width), f32::from(height))
    });
    let gpui = cx.displays().first().map(|it| it.bounds().size);
    let gpui = gpui.map_or("none".into(), |it| {
        format!("{}x{}", f32::from(it.width), f32::from(it.height))
    });
    let panel = stand.panel.as_ref().map(|it| it.read(cx));
    let shortcuts = match &stand.shortcuts {
        Ok(_) => "offered",
        Err(error) => error,
    };
    [
        ("bars", shown.join(" ")),
        ("monitor", monitor),
        ("gpui-size", gpui),
        (
            "permit",
            KeyboardPermit::from_environment().is_some().to_string(),
        ),
        ("panel", panel.is_some_and(Panel::is_open).to_string()),
        (
            "grabbing",
            panel.is_some_and(Panel::is_grabbing).to_string(),
        ),
        ("last", stand.last.clone()),
        ("text", field(demo.search())),
        ("secret", field(demo.code())),
        ("popup-text", field(&stand.popup_field)),
        ("shortcuts", shortcuts.to_owned()),
        ("pressed", stand.pressed.to_string()),
        ("bar-presses", stand.bar_presses.to_string()),
        ("bus", stand.names.is_some_and(|it| it > 0).to_string()),
        ("owners", stand.owners.to_string()),
    ]
    .map(|(name, value)| format!("{name}: {value}\n"))
    .concat()
}

fn command(line: &str, cx: &mut App) -> String {
    let words: Vec<_> = line.split_whitespace().collect();
    match words[..] {
        ["status"] => return status(cx),
        ["open"] => open(cx),
        ["close"] => close(cx),
        ["toggle"] => toggle(cx),
        ["quit"] => cx.quit(),
        ["secret"] => focus(true, cx),
        ["search"] => focus(false, cx),
        ["layer", name] => {
            let layer = match name {
                "bottom" => Layer::Bottom,
                "top" => Layer::Top,
                _ => Layer::Overlay,
            };
            change(|spec| spec.layer = layer, cx);
        }
        ["size", width, height] => {
            if let (Ok(width), Ok(height)) = (width.parse(), height.parse()) {
                change(|spec| spec.size = size(px(width), px(height)), cx);
            }
        }
        _ => return format!("unknown command {line:?}\n"),
    }
    "ok\n".into()
}

fn socket() -> Result<PathBuf> {
    let folder = std::env::var_os("XDG_RUNTIME_DIR").context("no runtime folder")?;
    Ok(PathBuf::from(folder).join("she3list-stand.sock"))
}

type Asked = (String, oneshot::Sender<String>);

async fn serve(mut questions: Sender<Asked>) {
    let path = socket().expect("a runtime folder");
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).expect("the socket");
    while let Ok((stream, _)) = listener.accept().await {
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        let _ = stream.read_line(&mut line).await;
        let (reply, answer) = oneshot::channel();
        if questions.send((line, reply)).await.is_err() {
            return;
        }
        if let Ok(answer) = answer.await {
            let _ = stream.get_mut().write_all(answer.as_bytes()).await;
        }
    }
}

enum Bus {
    Names(usize),
    Owner,
}

/// Follows the session bus through zbus, without tokio.
async fn watch_bus(mut events: Sender<Bus>) {
    let watch = async {
        let connection = zbus::Connection::session().await?;
        let bus = zbus::fdo::DBusProxy::new(&connection).await?;
        let mut changes = bus.receive_name_owner_changed().await?;
        let _ = events.send(Bus::Names(bus.list_names().await?.len())).await;
        while changes.next().await.is_some() {
            let _ = events.send(Bus::Owner).await;
        }
        zbus::Result::Ok(())
    };
    if let Err(error) = watch.await {
        eprintln!("bus: {error}");
    }
}

fn start(cx: &mut App) {
    cx.set_quit_mode(QuitMode::Explicit);
    platform::init(cx);
    kit::init(cx).expect("the font");

    let demo = cx.new(gallery::demo::folded);
    let permit = KeyboardPermit::from_environment();
    let shortcut = Shortcut {
        id: "panel".into(),
        description: "Open the test panel".into(),
    };
    let shortcuts = Shortcuts::offer(
        "she3list-stand",
        &[shortcut],
        |event, cx| match event {
            ShortcutEvent::Pressed(_) => {
                stand(cx).update(cx, |stand, _| stand.pressed += 1);
                toggle(cx);
            }
            ShortcutEvent::Released(_) => {}
            ShortcutEvent::Lost(error) => eprintln!("shortcuts: {error}"),
        },
        cx,
    );
    let tasks = vec![
        listen(cx, 8, serve, |(line, reply): Asked, cx| {
            let _ = reply.send(command(&line, cx));
        }),
        listen(cx, 8, watch_bus, |event, cx| {
            stand(cx).update(cx, |stand, _| match event {
                Bus::Names(count) => stand.names = Some(count),
                Bus::Owner => stand.owners += 1,
            });
        }),
    ];
    let popup_field = cx.new(TextField::new);
    let entity = cx.new(|_| Stand {
        bars: None,
        panel: None,
        demo,
        spec: Spec {
            namespace: "she3list-stand-panel".into(),
            display: None,
            layer: Layer::Overlay,
            anchor: Anchor::LEFT | Anchor::BOTTOM,
            margin: Margin {
                left: px(8.),
                bottom: px(56.),
                ..Default::default()
            },
            size: size(px(453.), px(400.)),
            reserved: None,
            // The panel decides by its permit.
            input: Input::None,
        },
        popup: None,
        popup_field,
        shortcuts: shortcuts.map_err(|error| format!("{error:#}").replace('\n', " ")),
        pressed: 0,
        bar_presses: 0,
        last: "none".into(),
        names: None,
        owners: 0,
        _tasks: tasks,
    });
    cx.set_global(TheStand(entity.clone()));
    let bar = BarSpec {
        namespace: "she3list-stand-bar".into(),
        edge: Edge::Bottom,
        height: px(48.),
        reserves: false,
        // On a desktop somebody works on, let presses through.
        pointer: permit.is_some(),
    };
    let bars = Bars::open(bar, |_, cx| cx.new(|_| Bar).into(), cx);
    entity.update(cx, |stand, _| stand.bars = Some(bars));

    // The stand closes its panel on Escape; a real shell asks its engine.
    cx.observe_keystrokes(|event, _, cx| {
        if event.keystroke.key == "escape" {
            cx.defer(close);
        }
    })
    .detach();
}

fn main() -> Result<()> {
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("warn"));
    let words: Vec<String> = std::env::args().skip(1).collect();
    if words.first().is_some_and(|it| it == "run") {
        let app = gpui_platform::application().with_assets(kit::assets::Assets);
        app.run(start);
        let _ = std::fs::remove_file(socket()?);
        return Ok(());
    }
    let mut stream = std::os::unix::net::UnixStream::connect(socket()?)?;
    writeln!(stream, "{}", words.join(" "))?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    print!("{answer}");
    Ok(())
}
