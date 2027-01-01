//! What a screen reader is told of every state of every panel.

use gpui::{AnyView, Context, IntoElement, Render, TestAppContext, VisualTestContext, Window};

struct Root(AnyView);

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

/// Everything a screen reader is told of in the scenes whose name begins like this: the
/// name of the scene, and what is said of the thing. GPUI panics if two things on one
/// screen cannot be told apart.
fn told(cx: &mut TestAppContext, scenes: &str) -> Vec<(String, serde_json::Value)> {
    cx.update(|cx| {
        kit::init(cx).expect("the font");
        cx.set_reduce_motion(true);
    });
    let mut all = Vec::new();
    for scene in gallery::scenes() {
        if !scene.name.starts_with(scenes) {
            continue;
        }
        let build = scene.build.clone();
        let window = cx.open_window(scene.size, |window, cx| Root(build(window, cx)));
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.simulate_accessibility_activation();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let tree = cx.update(|window, _| window.debug_a11y_tree_json());
        let tree = tree.expect("a tree of what is told");
        let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
        let things = tree["nodes"].as_object().unwrap().values();
        all.extend(things.map(|it| (scene.name.to_string(), it["aria"].clone())));
    }
    assert!(!all.is_empty(), "no scene begins with {scenes:?}");
    all
}

/// The sheet of the sample shows pictures of buttons. They do nothing.
const PICTURES: &str = "state-sheet";
/// Roles that hold others and need no name.
const NAMELESS: [&str; 4] = ["Window", "List", "TabList", "Group"];

#[gpui::test]
fn everything_in_a_panel_has_a_name(cx: &mut TestAppContext) {
    for (scene, thing) in told(cx, "state-") {
        if scene == PICTURES {
            continue;
        }
        let role = thing["role"].as_str().unwrap();
        let named = thing["label"].as_str().is_some_and(|it| !it.is_empty());
        let answers = thing["on_action"].is_array();
        assert!(
            named || (NAMELESS.contains(&role) && !answers),
            "in the scene {scene} a {role} has no name: {thing}. Give its data a name where \
             the panel or ui/frame/src/draw.rs makes it"
        );
    }
}

/// The reason of the engine reaches the switch.
#[gpui::test]
fn a_switch_that_sleeps_says_why(cx: &mut TestAppContext) {
    let told = told(cx, "state-editing");
    let mut switches = told.iter().filter(|(_, it)| it["role"] == "Switch");
    let found = switches.find(|(_, it)| it["label"] == "First choice");
    let (_, switch) = found.expect("the switch that sleeps");
    let why = switch["description"].as_str().unwrap_or_default();
    assert!(why.ends_with("is not joined"), "{switch}");
}
