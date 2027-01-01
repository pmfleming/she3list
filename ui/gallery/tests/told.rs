//! What a screen reader is told of every state of every panel.

use frame::unsaid::nothing_unsaid;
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

/// The reason is that of the panel, and not one that the frame puts in its place.
#[gpui::test]
fn what_sleeps_in_a_scene_says_why(cx: &mut TestAppContext) {
    cx.update(|cx| {
        kit::init(cx).expect("the font");
        cx.set_reduce_motion(true);
    });
    for scene in gallery::scenes() {
        let build = scene.build.clone();
        cx.open_window(scene.size, |window, cx| Root(build(window, cx)));
        cx.run_until_parked();
        nothing_unsaid(&format!("the scene {}", scene.name));
    }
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

/// What a screen reader is told of the thing with this role and name in a scene, beside
/// both.
fn description(cx: &mut TestAppContext, scene: &str, role: &str, name: &str) -> String {
    let told = told(cx, scene);
    let same = |it: &&(String, serde_json::Value)| it.1["role"] == role && it.1["label"] == name;
    let found = told.iter().find(same);
    let (_, thing) = found.unwrap_or_else(|| panic!("{scene} has no {role} {name:?}"));
    thing["description"].as_str().unwrap_or_default().to_owned()
}

/// The reason of the engine reaches the switch.
#[gpui::test]
fn a_switch_that_sleeps_says_why(cx: &mut TestAppContext) {
    let why = description(cx, "state-editing", "Switch", "First choice");
    assert_eq!(why, "Moss is not joined");
}

/// The line around the switch answers a press too, so it says the same.
#[gpui::test]
fn a_field_that_does_not_apply_says_why(cx: &mut TestAppContext) {
    let why = description(cx, "state-editing", "Group", "First choice");
    assert_eq!(why, "Moss is not joined");
}

/// While the service is busy the engine has the sentence, not the panel.
#[gpui::test]
fn looking_again_says_why_it_has_to_wait(cx: &mut TestAppContext) {
    let why = description(cx, "state-refreshing", "Button", "Look around");
    assert_eq!(why, "Still looking");
}

/// Enter opens the page in any case, so the button takes a press and the panel answers it.
#[gpui::test]
fn a_button_that_only_looks_asleep_says_why(cx: &mut TestAppContext) {
    let why = description(cx, "state-time-noforecast", "Button", "Move the time");
    assert_eq!(why, "No hours known to move along");
}

/// The line that is searched with sleeps together with the radio.
#[gpui::test]
fn a_search_that_sleeps_says_why(cx: &mut TestAppContext) {
    let why = description(cx, "state-off", "Search", "Search");
    assert_eq!(why, "The radio is off");
}
