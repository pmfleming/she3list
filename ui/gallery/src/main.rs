//! Shows a scene of the gallery in a layer-shell window.
//!
//! ```text
//! gallery              the names of the scenes
//! gallery frame        shows one, until the program is stopped
//! ```
//!
//! The window lets every key and press through, so looking at a scene does not
//! disturb the desktop under it. With `SHE3LIST_KEYBOARD=take` it is a panel that
//! can be used: it has the keyboard, and Escape or a press outside closes it.

use gallery::{Scene, scenes};
use gpui::layer_shell::{Anchor, Layer};
use gpui::{
    AnyView, App, AppContext as _, Context, IntoElement, QuitMode, Render, Styled as _, Window, div,
};
use platform::panel::{Panel, PanelEvent};
use platform::safety::KeyboardPermit;
use platform::surface::{Input, Margin, Spec};

/// A scene is made for a window; this waits for it.
struct Shown {
    scene: Scene,
    view: Option<AnyView>,
}

impl Render for Shown {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let build = self.scene.build.clone();
        let view = self.view.get_or_insert_with(|| build(window, cx));
        gpui::ParentElement::child(div().size_full(), view.clone())
    }
}

fn show(scene: Scene, cx: &mut App) {
    cx.set_quit_mode(QuitMode::Explicit);
    platform::init(cx);
    kit::init(cx).expect("the font");
    let spec = Spec {
        namespace: "she3list-gallery".into(),
        display: None,
        layer: Layer::Overlay,
        // Hyprland centres what hangs on no edge.
        anchor: Anchor::empty(),
        margin: Margin::default(),
        size: scene.size,
        reserved: None,
        input: Input::None,
    };
    let content = cx.new(|_| Shown { scene, view: None });
    let permit = KeyboardPermit::from_environment();
    let panel = Panel::open(spec, permit, Vec::new(), content, cx);
    cx.subscribe(&panel, |_, event, cx| {
        if let PanelEvent::Closed(reason) = event {
            log::info!("closed: {reason:?}");
            cx.quit();
        }
    })
    .detach();
    cx.observe_keystrokes(move |event, _, cx| {
        if event.keystroke.key == "escape" {
            panel.update(cx, |panel, cx| panel.close(cx));
        }
    })
    .detach();
}

fn main() {
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("info"));
    let scenes = scenes();
    let Some(wanted) = std::env::args().nth(1) else {
        for scene in &scenes {
            println!("{}", scene.name);
        }
        return;
    };
    let Some(scene) = scenes.into_iter().find(|it| it.name == wanted) else {
        eprintln!("no scene {wanted:?}; `gallery` alone lists them");
        std::process::exit(2);
    };
    gpui_platform::application()
        .with_assets(kit::assets::Assets)
        .run(move |cx| show(scene, cx));
}
