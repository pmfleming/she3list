//! Scenes of the level that is a fan of waves, of seats with lines between them, and of
//! the small parts that say that something is not certain.

use gpui::{
    AnyElement, App, IntoElement as _, ParentElement as _, ScrollHandle, Styled as _, Window, div,
    px,
};
use kit::chart::{Drawing, Mark};
use kit::fan::{Fan, FanData, HEIGHT, Hold, Waves};
use kit::flow::{self, Column, ColumnData, Flow, Seat, Stand, jack, seat, wire};
use kit::list::{Item, List};
use kit::row::{Fact, RowData};
use kit::seam::Reporter;
use kit::status::Tone;
use kit::switch::{Belongs, Position, Switch, SwitchData};
use kit::theme::palette;
use kit::tokens::Hue;
use kit::{Art, Sign};

use crate::scenes::sheet;

/// The width of the column.
const WIDE: f32 = 206.;
/// The width of one fan.
const WIDTH: f32 = 176.;

/// A level in percent, and what is special about it.
fn fan(id: u32, name: &'static str, hue: Hue, percent: Option<u8>) -> FanData {
    FanData {
        id,
        name: name.into(),
        asleep: None,
        value: percent.map_or("Not known".into(), |it| format!("{it}%").into()),
        hue,
        share: percent.map(|it| f32::from(it.min(100)) / 100.),
        waves: Waves::Plain,
        hold: Hold::Known,
        was: None,
        typed: None,
        sign: None,
        says: "".into(),
    }
}

/// A level in all the ways it can stand.
pub fn fans(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let all = [
        [
            fan(1, "An ordinary one", Hue::Steel, Some(85)),
            FanData {
                was: Some(0.85),
                ..fan(2, "In the hand", Hue::Steel, Some(40))
            },
            FanData {
                typed: Some(0.07),
                value: "7%".into(),
                was: Some(0.6),
                ..fan(3, "Typed", Hue::Teal, Some(60))
            },
            FanData {
                waves: Waves::Quiet,
                sign: Some(Sign::Mute),
                says: "Muted".into(),
                ..fan(4, "Muted", Hue::Sage, Some(70))
            },
            fan(5, "At nothing", Hue::Rose, Some(0)),
        ],
        [
            FanData {
                waves: Waves::Poor,
                says: "Call quality".into(),
                ..fan(6, "Worse than it could be", Hue::Steel, Some(60))
            },
            FanData {
                hold: Hold::Asked,
                ..fan(7, "Asked for", Hue::Clay, Some(35))
            },
            FanData {
                hold: Hold::Unsure,
                value: "80%?".into(),
                says: "Not confirmed".into(),
                ..fan(8, "Not confirmed", Hue::Steel, Some(80))
            },
            fan(9, "Louder than it was recorded", Hue::Lilac, Some(140)),
            fan(10, "That nobody knows", Hue::Rose, None),
        ],
    ];
    let row = |fans: [FanData; 5]| {
        let place = |data| {
            let place = div().flex_none().w(px(WIDTH)).h(px(HEIGHT));
            place.child(Fan::new(data, WIDTH, &none))
        };
        div().flex().gap(px(28.)).children(fans.map(place))
    };
    sheet(cx).children(all.map(row)).into_any_element()
}

/// Seats, and the lines from them to one place.
pub fn seats(_: &mut Window, cx: &mut App) -> AnyElement {
    let colours = *palette(cx);
    let place = |art: Art, hue, name: &'static str, value: (Option<Sign>, &'static str)| Seat {
        icon: art.into(),
        hue,
        live: false,
        name: name.into(),
        note: "".into(),
        sign: value.0,
        value: value.1.into(),
        tone: Tone::Plain,
        says: "".into(),
        stand: Stand::Plain,
    };
    let loud = place(Art::Web, Hue::Sand, "It plays", (None, "40%"));
    let still = place(Art::Music, Hue::Sage, "Muted", (Some(Sign::Mute), "Muted"));
    let used = Seat {
        live: true,
        stand: Stand::Chosen,
        ..place(Art::Laptop, Hue::Steel, "The one that is set", (None, ""))
    };
    let marked = Seat {
        stand: Stand::Marked,
        ..place(
            Art::Monitor,
            Hue::Teal,
            "The marker is here",
            (Some(Sign::Pin), "It would go here"),
        )
    };
    let aside = Seat {
        stand: Stand::Aside,
        ..place(Art::Code, Hue::Steel, "It has no part in this", (None, ""))
    };
    let unsure = Seat {
        tone: Tone::Warn,
        ..place(Art::Buds, Hue::Steel, "Nobody knows", (None, "85%?"))
    };
    let long = place(
        Art::Speaker,
        Hue::Clay,
        "A name that is far too long for one seat",
        (None, ""),
    );
    let all = [
        (loud, Some((0.4, Flow::Moving(Hue::Sand)))),
        (still, Some((0.1, Flow::Still))),
        (used, Some((1., Flow::Moving(Hue::Steel)))),
        (marked, Some((0.3, Flow::Meant))),
        (aside, None),
        (unsure, Some((0.6, Flow::Unsure))),
        (long, Some((0., Flow::Moving(Hue::Clay)))),
    ];
    let middle = flow::MIDDLE;
    let mut marks: Vec<Mark> = Vec::new();
    for (at, (_, line)) in all.iter().enumerate() {
        let y = seat(all.len(), at, middle);
        let flow = line.map_or(Flow::Still, |it| it.1);
        if let Some((share, flow)) = line {
            marks.push(wire((206., y), (320., middle), *share, *flow, &colours));
        }
        marks.extend(jack((206., y), flow, &colours));
    }
    marks.push(Mark::Disc((320., middle), 22., colours.control));
    let data = ColumnData {
        id: 1,
        name: "Things on their seats".into(),
        asleep: None,
        places: all.map(|it| it.0).into(),
        before: "2 more ↑".into(),
        after: "1 more ↓".into(),
        says: "At The marker is here, 6 of 10".into(),
    };
    let column = Column::new(data, WIDE, &Reporter::none()).inset(8.);
    let place = div().absolute().left(px(0.)).top(px(0.)).w(px(WIDE));
    sheet(cx)
        .child(
            div()
                .relative()
                .flex_none()
                .h(px(flow::HEIGHT))
                .child(Drawing::new(marks))
                .child(place.h(px(flow::HEIGHT)).child(column)),
        )
        .into_any_element()
}

/// Switches that nobody can vouch for, and rows with a warning among their signs.
pub fn doubts(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let switch = |id, name: &'static str, position, letter: bool| {
        let data = SwitchData {
            id,
            belongs: Belongs::Field,
            name: name.into(),
            position,
            asleep: None,
            key: letter.then(|| "W".into()),
            sign: letter.then_some(Sign::Mic),
            lit: false,
        };
        Switch::new(data, &none)
    };
    let switches = div().flex().gap(px(20.)).children([
        switch(1, "On", Position::On, true),
        switch(2, "Perhaps on", Position::Doubt, true),
        switch(3, "Not known", Position::Unknown, true),
        switch(4, "Perhaps on, without a key", Position::Doubt, false),
    ]);
    let row = |id, art, name: &'static str, fact| RowData {
        fact,
        ..RowData::new(id, art, Hue::Steel, name)
    };
    let rows = [
        RowData {
            signs: vec![(Sign::Call, "Call quality".into(), Tone::Warn)],
            live: true,
            lamp: Some(("In use".into(), Tone::Ok)),
            ..row(1, Art::Buds, "Worse than it could be", Fact::None)
        },
        RowData {
            signs: vec![
                (Sign::Call, "Call quality".into(), Tone::Warn),
                (Sign::Ear, "Somebody listens".into(), Tone::Plain),
            ],
            fact: Fact::Told(Sign::Mic, "Open?".into(), Tone::Warn),
            ..row(2, Art::BudMic, "With other signs", Fact::None)
        },
        row(
            3,
            Art::Monitor,
            "Not confirmed",
            Fact::Text("85%?".into(), Tone::Warn),
        ),
    ];
    let rows = rows.into_iter().map(Item::Row).collect();
    let list = List::new(rows, &ScrollHandle::new(), &none);
    sheet(cx)
        .child(switches)
        .child(div().h(px(200.)).child(list))
        .into_any_element()
}
