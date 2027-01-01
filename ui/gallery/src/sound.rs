//! Scenes of the level that is a fan of waves, of seats with lines between them, and of
//! the small parts that say that something is not certain.

use gpui::{
    AnyElement, App, IntoElement as _, ParentElement as _, ScrollHandle, Styled as _, Window, div,
    px,
};
use kit::chart::{Drawing, Mark, wide};
use kit::fan::{Fan, FanData, HEIGHT, Hold, Waves};
use kit::flow::{Flow, HIGH, Seat, Stand, count, jack, seat, wire};
use kit::list::{Item, List};
use kit::row::{Fact, RowData};
use kit::seam::{Part, Reporter, Spot};
use kit::status::Tone;
use kit::switch::{Position, Switch, SwitchData};
use kit::theme::palette;
use kit::tokens::Hue;
use kit::{Art, Sign};

use crate::scenes::sheet;

/// The width of one fan.
const WIDTH: f32 = 176.;

fn fan(id: u32, hue: Hue, level: Option<u32>) -> FanData {
    FanData {
        id,
        name: "Level".into(),
        asleep: None,
        value: level.map_or("Not known".into(), |it| format!("{it}%").into()),
        hue,
        level,
        waves: Waves::Plain,
        hold: Hold::Known,
        was: None,
        typed: None,
        sign: None,
    }
}

/// A level in all the ways it can stand.
pub fn fans(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let all = [
        [
            fan(1, Hue::Steel, Some(85)),
            FanData {
                was: Some(85),
                ..fan(2, Hue::Steel, Some(40))
            },
            FanData {
                typed: Some(7),
                was: Some(60),
                ..fan(3, Hue::Teal, Some(60))
            },
            FanData {
                waves: Waves::Quiet,
                sign: Some(Sign::Mute),
                ..fan(4, Hue::Sage, Some(70))
            },
            fan(5, Hue::Rose, Some(0)),
        ],
        [
            FanData {
                waves: Waves::Poor,
                ..fan(6, Hue::Steel, Some(60))
            },
            FanData {
                hold: Hold::Asked,
                ..fan(7, Hue::Clay, Some(35))
            },
            FanData {
                hold: Hold::Unsure,
                ..fan(8, Hue::Steel, Some(80))
            },
            fan(9, Hue::Lilac, Some(140)),
            fan(10, Hue::Rose, None),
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
pub fn seats(window: &mut Window, cx: &mut App) -> AnyElement {
    let colours = *palette(cx);
    let place = |art: Art, hue, name: &'static str, note: Option<(Sign, &'static str)>| Seat {
        icon: art.into(),
        hue,
        used: false,
        name: name.into(),
        note: note.map(|(sign, text)| (Some(sign), text.into())),
        warns: false,
        stand: Stand::Plain,
    };
    let loud = Seat {
        note: Some((None, "40%".into())),
        ..place(Art::Web, Hue::Sand, "It plays", None)
    };
    let still = place(Art::Music, Hue::Sage, "Muted", Some((Sign::Mute, "Muted")));
    let used = Seat {
        used: true,
        stand: Stand::Chosen,
        ..place(Art::Laptop, Hue::Steel, "The one that is set", None)
    };
    let marked = Seat {
        stand: Stand::Marked,
        ..place(
            Art::Monitor,
            Hue::Teal,
            "The marker is here",
            Some((Sign::Pin, "It would go here")),
        )
    };
    let aside = Seat {
        stand: Stand::Aside,
        ..place(Art::Code, Hue::Steel, "It has no part in this", None)
    };
    let unsure = Seat {
        note: Some((None, "85%?".into())),
        warns: true,
        ..place(Art::Buds, Hue::Steel, "Nobody knows", None)
    };
    let long = place(
        Art::Speaker,
        Hue::Clay,
        "A name that is far too long for one seat",
        None,
    );
    let all = [
        (loud, Some((40, Flow::Lit(Hue::Sand)))),
        (still, Some((10, Flow::Still))),
        (used, Some((100, Flow::Lit(Hue::Steel)))),
        (marked, Some((30, Flow::Meant))),
        (aside, None),
        (unsure, Some((60, Flow::Unsure))),
        (long, Some((0, Flow::Lit(Hue::Clay)))),
    ];
    let middle = 289.;
    let mut marks: Vec<Mark> = Vec::new();
    for (at, (place, line)) in all.iter().enumerate() {
        let y = seat(all.len(), at, middle);
        let flow = line.map_or(Flow::Still, |it| it.1);
        if let Some((level, flow)) = line {
            marks.push(wire((206., y), (320., middle), *level, *flow, &colours));
        }
        marks.extend(jack((206., y), flow, &colours));
        let measure = |text: &str, letters| wide(text, letters, window);
        marks.extend(place.marks((8., 190.), y, &colours, &measure));
    }
    marks.push(Mark::Disc((320., middle), 22., colours.control));
    marks.push(count("2 more ↑".into(), (8., 190.), 0., &colours));
    let last = 2. * middle - HIGH / 2.;
    marks.push(count("1 more ↓".into(), (8., 190.), last, &colours));
    sheet(cx)
        .child(
            div()
                .relative()
                .flex_none()
                .h(px(2. * middle))
                .child(Drawing::new(marks)),
        )
        .into_any_element()
}

/// Switches that nobody can vouch for, and rows with a warning among their signs.
pub fn doubts(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let switch = |id, position, letter: bool| {
        let data = SwitchData {
            part: Part::Field(id, Spot::Whole),
            name: "Example".into(),
            position,
            asleep: None,
            key: letter.then(|| "W".into()),
            sign: letter.then_some(Sign::Mic),
            lit: false,
        };
        Switch::new(data, &none)
    };
    let switches = div().flex().gap(px(20.)).children([
        switch(1, Position::On, true),
        switch(2, Position::Doubt, true),
        switch(3, Position::Unknown, true),
        switch(4, Position::Doubt, false),
    ]);
    let row = |id, art, name: &'static str, fact| RowData {
        fact,
        ..RowData::new(id, art, Hue::Steel, name)
    };
    let rows = [
        RowData {
            warns: Some(Sign::Call),
            live: true,
            lamp: Some(Tone::Ok),
            ..row(1, Art::Buds, "Worse than it could be", Fact::None)
        },
        RowData {
            warns: Some(Sign::Call),
            marks: vec![Sign::Ear],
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
