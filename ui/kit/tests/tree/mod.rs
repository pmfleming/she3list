//! What GPUI tells assistive technology, and that it is what was put on the elements.
//!
//! Other crates take this file in with `#[path]`.

#![allow(dead_code, reason = "not every test asks for everything")]

use gpui::VisualTestContext;
use kit::drawn::{self, Drawn};
use kit::reason::Reason;
use serde_json::Value;

/// All that is told of the window, as GPUI writes it. GPUI panics if two things cannot be
/// told apart.
pub fn tree(cx: &mut VisualTestContext) -> Value {
    if !cx.update(|window, _| window.is_a11y_active()) {
        cx.simulate_accessibility_activation();
    }
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let tree = cx.update(|window, _| window.debug_a11y_tree_json());
    serde_json::from_str(&tree.expect("a tree of what is told")).unwrap()
}

/// What is told of each thing in it, without the window itself.
pub fn things(tree: &Value) -> Vec<Value> {
    let root = tree["root"].as_str();
    let nodes = tree["nodes"].as_object().unwrap().iter();
    let things = nodes.filter(|(id, _)| Some(id.as_str()) != root);
    things.map(|(_, node)| node["aria"].clone()).collect()
}

/// A word of it. Empty if there is none.
pub fn said<'a>(thing: &'a Value, key: &str) -> &'a str {
    thing[key].as_str().unwrap_or_default()
}

/// What is told and was not put on, and what was put on and is not told. Draws the window
/// once more.
pub fn apart(cx: &mut VisualTestContext) -> Vec<String> {
    drawn::watch();
    drawn::take();
    let things = things(&tree(cx));
    let put: Vec<Drawn> = (drawn::take().into_iter())
        .filter(|it| it.seen && it.said.role().is_some())
        .collect();
    let is = |thing: &Value, drawn: &Drawn| {
        let told = &drawn.said;
        let why = told.asleep.as_ref().map_or("", |why| Reason::text(why));
        format!("{:?}", told.role().unwrap()) == said(thing, "role")
            && told.name().unwrap_or_default() == said(thing, "label")
            && said(thing, "description").ends_with(why)
    };
    let mut wrong = Vec::new();
    for thing in &things {
        if !put.iter().any(|drawn| is(thing, drawn)) {
            wrong.push(format!("told, and nobody put it on: {thing}"));
        }
    }
    for drawn in &put {
        if !things.iter().any(|thing| is(thing, drawn)) {
            wrong.push(format!("put on, and not told: {drawn:?}"));
        }
    }
    wrong
}
