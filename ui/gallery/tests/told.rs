//! What is told of every scene, and why what sleeps in it does.

#[path = "../../kit/tests/tree/mod.rs"]
mod tree;

use std::collections::{BTreeMap, BTreeSet};

use frame::unsaid::{nothing_unsaid, watch};
use gallery::Scene;
use gpui::{AnyView, Context, IntoElement, Render, TestAppContext, VisualTestContext, Window};
use kit::declare::components;
use kit::drawn;
use tree::said;

struct Root(AnyView);

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

/// Opens the scene in an application of its own, with somebody who listens.
fn open(scene: &Scene) -> VisualTestContext {
    watch();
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

/// The reason is that of the panel, and not one that the frame puts in its place. Also of
/// what the panel has and does not show.
#[gpui::test]
fn what_sleeps_in_a_scene_says_why(_: &mut TestAppContext) {
    for scene in gallery::scenes() {
        open(&scene);
        nothing_unsaid(&format!("the scene {}", scene.name));
    }
}

/// Nothing is told that did not come from a description, and nothing is left out.
#[gpui::test]
fn what_is_told_is_what_was_put_on(_: &mut TestAppContext) {
    for scene in gallery::scenes() {
        let wrong = tree::apart(&mut open(&scene));
        assert!(wrong.is_empty(), "{}: {}", scene.name, wrong.join("\n"));
    }
}

/// Who looks for an example of a component finds it in the scenes that it names.
#[gpui::test]
fn a_component_is_in_each_scene_that_it_names(_: &mut TestAppContext) {
    let mut seen = BTreeMap::new();
    for scene in gallery::scenes() {
        open(&scene);
        let drawn = drawn::take().into_iter().filter(|it| it.seen);
        let names: BTreeSet<_> = drawn.map(|it| it.said.component()).collect();
        seen.insert(scene.name.to_string(), names);
    }
    let mut wrong = Vec::new();
    for it in components() {
        for scene in it.scenes.iter().filter(|scene| seen.contains_key(**scene)) {
            if !seen[*scene].contains(it.type_name()) {
                wrong.push(format!(
                    "ui/kit/src/{}: `{}` names the scene {scene:?}, and is not in it. Name one \
                     that shows it.",
                    it.file(),
                    it.type_name()
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Roles that hold others and need no name.
const NAMELESS: [&str; 3] = ["List", "TabList", "Group"];

#[gpui::test]
fn everything_has_a_name_of_its_own(_: &mut TestAppContext) {
    let mut wrong = Vec::new();
    for scene in gallery::scenes() {
        let things = tree::named(&tree::tree(&mut open(&scene)));
        let mut names = BTreeMap::new();
        for (name, thing) in &things {
            let role = said(thing, "role");
            let answers = thing["on_action"].is_array();
            if name.is_empty() {
                if !NAMELESS.contains(&role) || answers {
                    wrong.push(format!("{}: a {role} has no name: {thing}", scene.name));
                }
            } else if let Some(other) = names.insert(name, role) {
                wrong.push(format!(
                    "{}: a {role} and a {other} are both called {name:?}",
                    scene.name
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "give what is told a name of its own where the scene, the panel or \
         ui/frame/src/draw.rs makes it:\n{}",
        wrong.join("\n")
    );
}

/// What a screen reader is told of the thing with this role and name in a scene, beside
/// both.
fn description(scene: &str, role: &str, name: &str) -> String {
    let all = gallery::scenes().into_iter();
    let found = all.into_iter().find(|it| it.name == *scene);
    let things = tree::things(&tree::tree(&mut open(&found.expect("the scene"))));
    let same = |it: &&serde_json::Value| said(it, "role") == role && said(it, "label") == name;
    let found = things.iter().find(same);
    let thing = found.unwrap_or_else(|| panic!("{scene} has no {role} {name:?}"));
    said(thing, "description").to_owned()
}

/// The reason of the engine reaches the switch.
#[gpui::test]
fn a_switch_that_sleeps_says_why(_: &mut TestAppContext) {
    let why = description("state-editing", "Switch", "First choice");
    assert_eq!(why, "Moss is not joined");
}

/// While the service is busy the engine has the sentence, not the panel.
#[gpui::test]
fn looking_again_says_why_it_has_to_wait(_: &mut TestAppContext) {
    let why = description("state-refreshing", "Button", "Look around");
    assert_eq!(why, "Busy · Still looking");
}

/// Enter opens the page in any case, so the button takes a press and the panel answers it.
#[gpui::test]
fn a_button_that_only_looks_asleep_says_why(_: &mut TestAppContext) {
    let why = description("state-time-noforecast", "Button", "Move the time");
    assert_eq!(why, "No hours known to move along");
}

/// The line that is searched with sleeps together with the radio.
#[gpui::test]
fn a_search_that_sleeps_says_why(_: &mut TestAppContext) {
    let why = description("state-off", "TextInput", "Find a thing here");
    assert_eq!(why, "The radio is off");
}
