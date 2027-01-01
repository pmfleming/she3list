//! What components say of themselves, and what assistive technology hears of it.

use gpui::{
    AnyElement, App, Context, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext,
    Window, div,
};
use kit::declare::{Asleep, Component as _, Described, Kind};
use kit::seam::{Part, Reporter, Spot};
use kit::switch::{Position, Switch, SwitchData};

type Draw = fn(&Reporter, &mut App) -> Vec<AnyElement>;

struct Stage(Draw);

impl Render for Stage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let drawn = (self.0)(&Reporter::none(), cx);
        div().size_full().flex().flex_col().children(drawn)
    }
}

/// What a screen reader is told of these, one line for each thing, further in for what
/// is inside another.
fn told(cx: &mut TestAppContext, draw: Draw) -> Vec<String> {
    fn walk(nodes: &serde_json::Value, id: &str, depth: usize, lines: &mut Vec<String>) {
        let node = &nodes[id];
        let said = |key: &str| {
            let value = &node["aria"][key];
            let words = match value.as_str() {
                Some(words) => words.to_owned(),
                None => value.to_string(),
            };
            (!value.is_null()).then(|| format!(" {key}={words}"))
        };
        let role = node["aria"]["role"].as_str().unwrap();
        let rest = ["label", "value", "description", "toggled", "selected"];
        let rest: String = rest.into_iter().filter_map(said).collect();
        if depth > 0 {
            lines.push(format!("{}{role}{rest}", "  ".repeat(depth - 1)));
        }
        for child in node["children"].as_array().into_iter().flatten() {
            walk(nodes, child.as_str().unwrap(), depth + 1, lines);
        }
    }
    cx.update(|cx| kit::init(cx).unwrap());
    let (_, cx) = cx.add_window_view(|_, _| Stage(draw));
    cx.simulate_accessibility_activation();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let tree = cx.update(|window, _| window.debug_a11y_tree_json());
    let tree: serde_json::Value = serde_json::from_str(&tree.unwrap()).unwrap();
    let mut lines = Vec::new();
    walk(
        &tree["nodes"],
        tree["root"].as_str().unwrap(),
        0,
        &mut lines,
    );
    lines
}

fn switch(id: u32, position: Position) -> SwitchData {
    SwitchData {
        part: Part::Field(id, Spot::Whole),
        name: "Wi-Fi".into(),
        position,
        asleep: false,
        letter: None,
        sign: None,
        lit: false,
    }
}

#[test]
fn a_switch_says_how_it_stands_and_what_it_reports() {
    let said = Switch::describe(&switch(7, Position::Mixed));
    let kind = Kind::Switch {
        name: "Wi-Fi".into(),
        position: Position::Mixed,
    };
    let part = Part::Field(7, Spot::Whole);
    assert_eq!(said, Described::new(kind).reports(part));
}

#[gpui::test]
fn a_switch_is_told_with_its_name_and_position(cx: &mut TestAppContext) {
    let told = told(cx, |reporter, _| {
        let all = [
            Position::Off,
            Position::On,
            Position::Mixed,
            Position::Unknown,
        ];
        let all = all.into_iter().zip(1..);
        all.map(|(position, id)| Switch::new(switch(id, position), reporter).into_any_element())
            .collect()
    });
    assert_eq!(
        told,
        [
            "Switch label=Wi-Fi toggled=False",
            "Switch label=Wi-Fi toggled=True",
            "Switch label=Wi-Fi toggled=Mixed",
            "Switch label=Wi-Fi toggled=Mixed",
        ]
    );
}

#[test]
fn an_empty_reason_is_none() {
    assert_eq!(Asleep::from(None), Asleep::No);
    assert_eq!(Asleep::from(Some("".into())), Asleep::Untold);
    let why = Asleep::from(Some("Not now".into()));
    assert_eq!(why, Asleep::Because("Not now".into()));
}
