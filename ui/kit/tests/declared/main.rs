//! What components say of themselves, and what assistive technology hears of it.
//!
//! Each file here is called as the file of the kit whose components it asks. What several of
//! them have in common is in `together.rs`.

mod address;
mod button;
mod chart;
mod chip;
mod choice;
mod fan;
mod field_row;
mod flow;
mod frame;
mod head;
mod lane;
mod lines;
mod list;
mod page;
mod picture;
mod question;
mod ring;
mod row;
mod scroll;
mod seek;
mod sheet;
mod slider;
mod status;
mod stepper;
mod switch;
mod tabs;
mod text_field;
mod tiles;
mod tip;
mod toast;
mod together;
mod vessel;

use gpui::{
    AnyElement, App, AppContext as _, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, Styled as _, TestAppContext, Window, div, px,
};
use kit::address::{Address, AddressData};
use kit::because;
use kit::button::{Button, ButtonData, Place};
use kit::chart::{Area, Chart, ChartData, Drawing, Fitted};
use kit::chip::{Badge, Chip};
use kit::choice::{Arrangement, Choice, ChoiceData, OptionData, Reel};
use kit::declare::{Component, Described, Kind, Reports, State, Typed, components};
use kit::fan::{Fan, FanData, Hold, Waves};
use kit::field_row::{Card, FieldData, FieldRow, FieldShape, Trouble};
use kit::flow::{Column, ColumnData, Seat, Stand as On};
use kit::frame::Frame;
use kit::head::{ListHead, PageBody, PageHead, Tile};
use kit::lane::{Handle, Handles, Lane, LaneData, Ruler, Shown};
use kit::lines::{
    ClockLine, Figures, KeyPart, KeysLine, Known, KnownLine, LogLine, Note, ReadLine,
};
use kit::list::{Item, List};
use kit::page::{Gauge, Gauges, Nothing, PageBones, PagePicture, Picked, Shelf, Stand, StandIn};
use kit::picture::{Artwork, Cover};
use kit::question::{Picture, Question};
use kit::reason::Reason;
use kit::ring::Ring;
use kit::row::{Chosen, Ends, Fact, Heading, Row, RowData, There, Work};
use kit::scroll::ScrollArea;
use kit::seam::{Id, Part, Reporter, Spot};
use kit::seek::{Seek, SeekData, SeekMark};
use kit::sheet::{Sheet, SheetCard};
use kit::slider::{End, Pair, PairData, Slider, SliderData};
use kit::status::{Status, StatusData, Tone};
use kit::stepper::{Stepper, StepperData};
use kit::switch::{Belongs, Position, Switch, SwitchData};
use kit::tabs::{TabData, Tabs, Tells};
use kit::text_field::TextField;
use kit::tiles::{Strip, TileData, Tiles};
use kit::tip::Tip;
use kit::toast::{Toast, ToastData};
use kit::tokens::Hue;
use kit::vessel::{Grips, GripsData, Vessel, VesselData};
use kit::{Art, Sign};

type Draw = dyn Fn(&Reporter, &mut App) -> Vec<AnyElement>;

struct Stage(Box<Draw>);

impl Render for Stage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let drawn = (self.0)(&Reporter::none(), cx);
        div().size_full().flex().flex_col().children(drawn)
    }
}

/// What a screen reader is told of these, one line for each thing, further in for what
/// is inside another.
fn told(
    cx: &mut TestAppContext,
    draw: impl Fn(&Reporter, &mut App) -> Vec<AnyElement> + 'static,
) -> Vec<String> {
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
    let (_, cx) = cx.add_window_view(|_, _| Stage(Box::new(draw)));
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

/// The words of something that can only be read, after what they are about.
fn words<C: Component>(data: &C::Data) -> String {
    match C::describe(data).kind {
        Kind::Words { name, text } => match name {
            Some(name) => format!("{name}: {text}"),
            None => text.to_string(),
        },
        kind => panic!("{} is {kind:?}", C::describe(data).component()),
    }
}

fn kind<C: Component>(data: &C::Data) -> Kind {
    C::describe(data).kind
}

/// It only gives other things their place.
fn holds<C: Component>(data: &C::Data) {
    assert_eq!(kind::<C>(data), Kind::Holder);
    assert_eq!(Kind::Holder.role(), None);
}

/// It is only to be seen.
fn adorns<C: Component>(data: &C::Data) {
    assert_eq!(kind::<C>(data), Kind::Ornament);
    assert_eq!(Kind::Ornament.role(), None);
}

/// A component that says what it is given.
struct Spoken;

impl Component for Spoken {
    type Data = Described;
    const PURPOSE: &'static str = "Says what it is given.";
    const SCENES: &'static [&'static str] = &[];

    fn describe(data: &Described) -> Described {
        data.clone()
    }
}

/// A message has words of its own beside its reason.
#[gpui::test]
fn a_reason_takes_no_other_words_away(cx: &mut TestAppContext) {
    let told = told(cx, |_, _| {
        let kind = Kind::Message {
            name: "Example disk".into(),
            text: "It is full".into(),
            tone: Tone::Warn,
        };
        let said = Described::new(kind).asleep(Some(because!("Not now").into()));
        vec![
            Spoken::said(&said)
                .put_on(div().id("both"), None)
                .into_any_element(),
        ]
    });
    let wanted = "Alert label=Example disk: It is full description=Not now";
    assert_eq!(told, [wanted]);
}

#[test]
fn a_declared_component_knows_its_file() {
    let all = components();
    let of = |name| all.iter().find(|it| it.type_name() == name).unwrap();
    assert_eq!(of("Switch").file(), "switch.rs");
    assert_eq!(of("Chart").file(), "chart/graph.rs");
}
