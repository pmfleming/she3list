//! What GPUI tells assistive technology, and that it is what was put on the elements.
//!
//! It is compared as JSON because GPUI gives a test what it tells in no other form:
//! `Window::debug_a11y_tree_json` is a string.
//!
//! Other crates take this file in with `#[path]`.

#![allow(dead_code, reason = "not every test asks for everything")]

use std::collections::HashMap;

use gpui::VisualTestContext;
use kit::declare::Described;
use kit::drawn::{self, Drawn};
use serde_json::{Value, json};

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

/// The same with the name that each goes by. An option is told inside of what is chosen, and a
/// thing on a picture inside of that, so it goes by both names: "Mode: Quiet".
pub fn named(tree: &Value) -> Vec<(String, Value)> {
    let nodes = tree["nodes"].as_object().unwrap();
    let mut groups = HashMap::new();
    for node in nodes.values() {
        for child in node["children"].as_array().into_iter().flatten() {
            groups.insert(child.as_str().unwrap(), said(&node["aria"], "label"));
        }
    }
    let things = nodes.iter().filter(|(id, _)| tree["root"] != id.as_str());
    let named = things.map(|(id, node)| {
        let thing = &node["aria"];
        let name = said(thing, "label");
        let name = match said(thing, "role") {
            "RadioButton" | "ListBoxOption" => format!("{}: {name}", groups[id.as_str()]),
            _ => name.to_owned(),
        };
        (name, thing.clone())
    });
    named.collect()
}

/// A word of it. Empty if there is none.
pub fn said<'a>(thing: &'a Value, key: &str) -> &'a str {
    thing[key].as_str().unwrap_or_default()
}

/// All that is told of this, as GPUI writes it.
fn told(said: &Described) -> Value {
    let stand = said.kind.stand();
    let answers = said.answers().iter().map(|it| format!("{it:?}"));
    let answers: Vec<_> = answers.collect();
    let all = [
        ("role", said.role().map(|it| format!("{it:?}").into())),
        ("label", said.name().map(|it| it.as_str().into())),
        (
            "description",
            said.description().map(|it| it.as_str().into()),
        ),
        ("value", stand.value.map(|it| it.as_str().into())),
        ("toggled", stand.on.map(|it| format!("{it:?}").into())),
        ("selected", stand.chosen.map(Value::from)),
        ("position_in_set", stand.at.map(Value::from)),
        ("size_of_set", stand.of.map(Value::from)),
        ("on_action", (!answers.is_empty()).then(|| json!(answers))),
    ];
    let all = all.into_iter();
    let all = all.filter_map(|(key, it)| Some((key.to_owned(), it?)));
    Value::Object(all.collect())
}

/// What is told and was not put on, and what was put on and is not told, one for one and in
/// all that is told of it. Draws the window once more.
pub fn apart(cx: &mut VisualTestContext) -> Vec<String> {
    let (things, put) = once(cx);
    differ(&things, &put)
}

/// What one drawing of the window tells, and what was put on in it.
pub fn once(cx: &mut VisualTestContext) -> (Vec<Value>, Vec<Drawn>) {
    drawn::watch();
    // Until nothing is left to be drawn.
    tree(cx);
    drawn::take();
    let tree = cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.debug_a11y_tree_json()
    });
    let put = drawn::take().into_iter().filter(|it| it.told);
    let tree = serde_json::from_str(&tree.expect("a tree of what is told")).unwrap();
    (things(&tree), put.collect())
}

/// The same of what is told and what was put on.
pub fn differ(things: &[Value], put: &[Drawn]) -> Vec<String> {
    let mut left: Vec<&Value> = things.iter().collect();
    let mut wrong = Vec::new();
    for drawn in put {
        let told = told(&drawn.said);
        match left.iter().position(|it| **it == told) {
            Some(at) => drop(left.swap_remove(at)),
            None => wrong.push(format!("put on, and not told so: {told} by {drawn:?}")),
        }
    }
    let left = left.into_iter();
    wrong.extend(left.map(|it| format!("told, and nobody put it on so: {it}")));
    wrong
}
