//! The bars, the panel that is open, and what opens and closes panels.

use std::path::PathBuf;

use frame::FrameEvent;
use futures::channel::mpsc::Sender;
use gpui::layer_shell::{Anchor, Layer};
use gpui::{App, AppContext as _, DisplayId, Entity, Global, Pixels, QuitMode, Task, px, size};
use kit::seam::Key;
use platform::bars::{BarSpec, Bars, Edge};
use platform::events::listen;
use platform::panel::{Panel, PanelEvent};
use platform::safety::KeyboardPermit;
use platform::shortcuts::{Shortcut, ShortcutEvent, Shortcuts};
use platform::surface::{Input, Margin, Spec};

use crate::bar::Bar;
use crate::link::{self, Asked, Command};
use crate::panels::{About, NAMES, Panels, Which};

/// The program's name in Hyprland's configuration, before the colon.
const APP: &str = "she3list";

const BAR: Pixels = px(48.);
/// Between a panel, the edge and the bar.
const GAP: Pixels = px(8.);
const HEIGHT: Pixels = px(815.);

struct Shell {
    bars: Option<Entity<Bars>>,
    panels: Panels,
    /// The panel that is open, or was open last.
    which: Which,
    /// Its window.
    panel: Option<Entity<Panel>>,
    /// Where it was opened last.
    display: Option<DisplayId>,
    /// Why it closed last, for the status.
    closed: String,
    shortcuts: Result<Shortcuts, String>,
    _link: Task<()>,
}

struct TheShell(Entity<Shell>);
impl Global for TheShell {}

fn shell(cx: &App) -> Entity<Shell> {
    cx.global::<TheShell>().0.clone()
}

/// The panel's window: in the corner over the bar, as wide as the panel wants to
/// be. On a small monitor the platform layer makes it smaller.
fn spec(width: Pixels, display: Option<DisplayId>) -> Spec {
    Spec {
        namespace: "she3list-panel".into(),
        display,
        layer: Layer::Overlay,
        anchor: Anchor::LEFT | Anchor::BOTTOM,
        margin: Margin {
            top: GAP,
            left: GAP,
            right: GAP,
            bottom: BAR + GAP,
        },
        size: size(width, HEIGHT),
        reserved: None,
        // The panel decides by its permit.
        input: Input::None,
    }
}

/// Which panel is open.
fn opened(cx: &App) -> Option<Which> {
    // The bars are drawn before the shell is all there.
    let TheShell(shell) = cx.try_global()?;
    let shell = shell.read(cx);
    let panel = shell.panel.as_ref()?;
    panel.read(cx).is_open().then_some(shell.which)
}

/// The panels, for the bars, and whether each is open.
pub fn panels(cx: &App) -> Vec<(About, bool)> {
    let Some(TheShell(shell)) = cx.try_global() else {
        return Vec::new();
    };
    let open = opened(cx);
    let about = shell.read(cx).panels.about().into_iter().enumerate();
    about.map(|(at, it)| (it, open == Some(at))).collect()
}

/// Opens a panel on `display`, or where the person is working. There is one at a
/// time: another one closes.
fn open(which: Which, display: Option<DisplayId>, cx: &mut App) {
    match opened(cx) {
        Some(it) if it == which => return,
        Some(_) => close(cx),
        None => {}
    }
    let entity = shell(cx);
    let panel = entity.update(cx, |shell, cx| {
        let bars = shell.bars.as_ref().map(|it| it.read(cx).windows(cx));
        // The panel may change its width while it opens, which is not news then.
        shell.which = which;
        shell.panel = None;
        let bars = bars.unwrap_or_default();
        shell.panels.open(which, spec, display, bars, cx)
    });
    cx.subscribe(&panel, |_, event, cx| {
        if let PanelEvent::Closed(reason) = event {
            let closed = format!("{reason:?}");
            log::info!("the panel closed: {closed}");
            shell(cx).update(cx, |shell, cx| {
                shell.closed = closed;
                redraw_bars(shell, cx);
            });
        }
    })
    .detach();
    entity.update(cx, |shell, cx| {
        shell.panel = Some(panel);
        shell.display = display;
        redraw_bars(shell, cx);
    });
}

fn close(cx: &mut App) {
    if let Some(panel) = shell(cx).read(cx).panel.clone() {
        panel.update(cx, |panel, cx| panel.close(cx));
    }
}

/// Opens a panel, or closes it.
pub fn toggle(which: Which, display: Option<DisplayId>, cx: &mut App) {
    if opened(cx) == Some(which) {
        close(cx);
    } else {
        open(which, display, cx);
    }
}

/// Their buttons show which panel is open.
fn redraw_bars(shell: &Shell, cx: &mut App) {
    let bars = shell.bars.as_ref().map(|it| it.read(cx).windows(cx));
    for bar in bars.unwrap_or_default() {
        // A bar whose monitor has just gone needs nothing.
        cx.defer(move |cx| {
            let _ = bar.update(cx, |_, window, _| window.refresh());
        });
    }
}

fn on_frame(which: Which, event: FrameEvent, cx: &mut App) {
    match event {
        // Any other key that nobody wanted has no meaning outside the panel.
        FrameEvent::Unused(press) if press.key == Key::Escape => cx.defer(close),
        FrameEvent::Unused(_) => {}
        FrameEvent::Width(width) => cx.defer(move |cx| {
            if opened(cx) != Some(which) {
                return;
            }
            let shell = shell(cx).read(cx);
            let spec = spec(width, shell.display);
            if let Some(panel) = shell.panel.clone() {
                panel.update(cx, |panel, cx| panel.set(spec, cx));
            }
        }),
        FrameEvent::OpenLog => log::warn!("the log of all panels is not built yet"),
        // Question 1 in `ui/kit-core/ENGINE.md` is what to do about it.
        FrameEvent::DraftLost(field) => log::warn!("a draft of field {} was lost", field.0),
    }
}

/// What the shell is doing. It never tells what was typed: this is for scripts, and
/// a panel may hold passwords.
fn status(cx: &App) -> String {
    let shell = shell(cx).read(cx);
    let bars = shell.bars.as_ref().map(|it| it.read(cx).shown_on(cx));
    let mut bars: Vec<String> = bars.iter().flatten().map(ToString::to_string).collect();
    bars.sort();
    let panel = shell.panel.as_ref().map(|it| it.read(cx));
    let stands = shell.panels.stands(shell.which, cx);
    let shortcuts = match &shell.shortcuts {
        Ok(_) => "offered",
        Err(error) => error,
    };
    let permit = KeyboardPermit::from_environment().is_some();
    [
        ("bars", bars.join(" ")),
        ("permit", permit.to_string()),
        ("shortcuts", shortcuts.to_owned()),
        ("panel", panel.is_some_and(Panel::is_open).to_string()),
        ("which", NAMES[shell.which].to_owned()),
        (
            "grabbing",
            panel.is_some_and(Panel::is_grabbing).to_string(),
        ),
        ("closed", shell.closed.clone()),
        ("at", stands.at.to_owned()),
        ("rows", stands.rows.to_string()),
    ]
    .map(|(name, value)| format!("{name}: {value}\n"))
    .concat()
}

fn command(command: Command, cx: &mut App) -> String {
    match command {
        Command::Status => return status(cx),
        Command::Open(which) => open(which, None, cx),
        Command::Close => close(cx),
        Command::Toggle(which) => toggle(which, None, cx),
        Command::Quit => cx.quit(),
    }
    "ok\n".into()
}

/// Starts everything. `socket` is where [`crate::link`] listens.
pub fn start(socket: PathBuf, cx: &mut App) {
    // A shell without windows is still a shell: all monitors can be off.
    cx.set_quit_mode(QuitMode::Explicit);
    platform::init(cx);
    kit::init(cx).expect("the font is in the program");

    let panels = Panels::new(on_frame, cx);
    let about = panels.about();
    let offered = about.iter().map(|it| Shortcut {
        id: it.shortcut.into(),
        description: it.does.into(),
    });
    let offered: Vec<_> = offered.collect();
    let shortcuts = Shortcuts::offer(
        APP,
        &offered,
        move |event, cx| match event {
            ShortcutEvent::Pressed(id) => {
                if let Some(which) = about.iter().position(|it| *id == *it.shortcut) {
                    toggle(which, None, cx);
                }
            }
            ShortcutEvent::Released(_) => {}
            ShortcutEvent::Lost(error) => {
                log::error!("the shortcuts are gone: {error}");
                shell(cx).update(cx, |shell, _| shell.shortcuts = Err(error));
            }
        },
        cx,
    )
    .map_err(|error| format!("{error:#}").replace('\n', " "));
    if let Err(error) = &shortcuts {
        // The bar and `she3list toggle` still open the panels.
        log::error!("no shortcuts: {error}");
    }
    let timer = cx.background_executor().clone();
    let source = |commands: Sender<Asked>| link::serve(socket, timer, commands);
    let link = listen(cx, 8, source, |(asked, reply): Asked, cx| {
        // Nobody listens any more: nothing to do about it.
        let _ = reply.send(command(asked, cx));
    });
    let entity = cx.new(|_| Shell {
        bars: None,
        panels,
        which: 0,
        panel: None,
        display: None,
        closed: "never".into(),
        shortcuts,
        _link: link,
    });
    cx.set_global(TheShell(entity.clone()));
    let bar = BarSpec {
        namespace: "she3list-bar".into(),
        edge: Edge::Bottom,
        height: BAR,
        // Not while another shell has its bar there: the windows would move.
        reserves: false,
        pointer: KeyboardPermit::from_environment().is_some(),
    };
    let bars = Bars::open(bar, |monitor, cx| cx.new(|_| Bar::new(monitor)).into(), cx);
    entity.update(cx, |shell, _| shell.bars = Some(bars));
}
