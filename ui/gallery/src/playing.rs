//! Scenes of the parts that show what plays.

use gpui::{AnyElement, App, IntoElement as _, ParentElement as _, Styled as _, Window, div, px};
use kit::because;
use kit::button::{Button, ButtonData, Place};
use kit::chip::Chip;
use kit::field_row::{Card, FieldData, FieldRow, FieldShape, Trouble};
use kit::lines::{ClockLine, Figures, KeyPart, KeysLine, Known, KnownLine};
use kit::picture::{Artwork, Cover, Picture};
use kit::row::{Fact, Row, RowData, Work};
use kit::seam::{Part, Reporter, Spot};
use kit::seek::{self, Seek, SeekData, SeekMark};
use kit::status::Tone;
use kit::switch::{Position, Switch, SwitchData};
use kit::theme::palette;
use kit::tiles::{Strip, TileData, Tiles};
use kit::tokens::{Hue, size};
use kit::{Art, Sign};

use crate::scenes::{apart, field, line, sheet};

/// Rings on a slope of colour: something with a middle, edges and corners.
fn rings(width: u32, height: u32) -> Cover {
    let at = |x: u32, y: u32| {
        let (across, down) = (x as f32 / width as f32, y as f32 / height as f32);
        let far = f32::hypot(
            x as f32 - width as f32 * 0.5,
            y as f32 - height as f32 * 0.5,
        );
        let dark = if (far / 30.) as u32 % 2 == 0 { 1. } else { 0.7 };
        let part = |light: f32| (light * dark * 255.) as u8;
        [
            part(0.45 + 0.4 * across),
            part(0.7 - 0.3 * down),
            part(0.55 + 0.2 * down),
            255,
        ]
    };
    let pixels = (0..width * height).flat_map(|n| at(n % width, n / width));
    let picture = Picture::new(width, height, pixels.collect());
    picture.map_or(Cover::Sign(Sign::Warn), Cover::Picture)
}

pub fn artwork(_: &mut Window, cx: &mut App) -> AnyElement {
    let picture = |at, cover, faded| {
        let name = format!("Example {at}").into();
        // As wide as in a card.
        apart(at).w(px(515.)).child(Artwork {
            cover,
            hue: Hue::Clay,
            faded,
            name,
        })
    };
    let column =
        |all: [gpui::Stateful<gpui::Div>; 2]| div().flex().flex_col().gap(px(8.)).children(all);
    let first = column([
        picture(1, rings(300, 300), false),
        picture(2, rings(320, 180), false),
    ]);
    let second = column([
        picture(3, Cover::Sign(Sign::Mic), false),
        picture(4, rings(200, 300), true),
    ]);
    sheet(cx)
        .child(line().gap(px(16.)).child(first).child(second))
        .into_any_element()
}

fn seek(id: u32, share: Option<f32>, mark: SeekMark, lit: bool) -> SeekData {
    SeekData {
        id,
        name: format!("Place {id}").into(),
        asleep: None,
        value: "1:35".into(),
        length: Some("4:24".into()),
        share,
        mark,
        lit,
        ticks: vec![0.227, 0.455, 0.682, 0.909],
    }
}

pub fn seeks(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let line = |(marked, editing), data: SeekData| {
        let shape = FieldShape::Wide(seek::HEIGHT);
        let row = FieldData {
            marked,
            editing,
            ..field(data.id, "", shape)
        };
        FieldRow::new(row, Seek::new(data, &none), &none)
    };
    let open = |id, share, mark, lit| SeekData {
        length: None,
        ..seek(id, share, mark, lit)
    };
    let here = SeekMark::Here;
    // Whether the marker is on it, and whether it is being edited.
    let (rest, marked, edited) = ((false, false), (true, false), (false, true));
    let lines = [
        line(rest, seek(1, Some(0.22), here, false)),
        line(marked, seek(2, Some(0.36), here, true)),
        line(edited, seek(3, Some(0.36), SeekMark::Aim(0.57), true)),
        line(edited, seek(4, Some(0.6), SeekMark::Aim(0.2), false)),
        line(
            rest,
            seek(5, Some(0.36), SeekMark::Asked(0.57), true),
        ),
        line(rest, seek(6, None, SeekMark::Asked(0.57), false)),
        line(rest, seek(7, Some(1.), SeekMark::None, false)),
        line(rest, open(8, None, SeekMark::None, false)),
        line(rest, open(9, Some(0.), SeekMark::None, true)),
    ];
    let card = Card::default().children(lines);
    sheet(cx).child(card).into_any_element()
}

pub fn clocks(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let ink = palette(cx).ink;
    let known = |sign, text: &'static str, keeps| Known {
        sign,
        text: text.into(),
        keeps,
    };
    let button = |id, sign, key, accent| {
        let data = ButtonData::new(id, sign, format!("Example {id}")).key(key);
        let button = Button::new(data, Place::Seat, &none).accent(accent);
        button.into_any_element()
    };
    let clock = |id, time: &'static str, figures, note: &'static str, first| ClockLine {
        time: time.into(),
        figures,
        note: note.into(),
        buttons: vec![first, button(id, Sign::SoundTo, "E", false)],
    };
    let aim = |id| button(id, Sign::Aim, "T", false);
    let clocks = Card::default()
        .child(KnownLine(vec![
            known(Sign::Person, "The Understudies", false),
            known(Sign::Disc, "Low Tide Letters", false),
            known(Sign::Gauge, "1.2×", true),
        ]))
        .child(KnownLine(vec![
            known(
                Sign::Person,
                "A very long name of many people who all played",
                false,
            ),
            known(
                Sign::Disc,
                "The equally long name of what they played on",
                false,
            ),
            known(Sign::Gauge, "1.2×", true),
        ]))
        .child(clock(21, "0:58", Figures::Still, "", aim(1)))
        .child(clock(22, "1:08:20", Figures::Lit, "", aim(2)))
        .child(clock(
            23,
            "2:30",
            Figures::Aimed,
            "+0:55",
            button(3, Sign::Go, "↵", true),
        ))
        .child(clock(24, "2:30", Figures::Asked, "Asked for", aim(4)))
        .child(clock(25, "—:—", Figures::Unknown, "", aim(5)));

    let key = |key: &'static str| KeyPart::Key(key.into());
    let keys = KeysLine {
        sign: Sign::Key,
        name: "Media keys".into(),
        parts: vec![
            key("Super"),
            key("Home"),
            KeyPart::Does(Sign::Back30, None),
            key("End"),
            KeyPart::Does(Sign::Pause, None),
            key("Insert"),
            KeyPart::Does(Sign::On30, Some(because!("It is at its end").into())),
        ],
    };
    let cover = rings(300, 300);
    let tile = |id, name: &'static str, buttons, asleep| TileData {
        id,
        name: name.into(),
        strip: Strip {
            cover: cover.clone(),
            buttons,
        },
        asleep,
    };
    let tracks = vec![(Sign::Prev, true), (Sign::Play, true), (Sign::Next, true)];
    let seconds = vec![
        (Sign::Back30, true),
        (Sign::Play, true),
        (Sign::On30, false),
    ];
    let tiles = Tiles {
        id: 1,
        name: "Buttons".into(),
        asleep: None,
        tiles: vec![
            tile(0, "Chosen", tracks.clone(), None),
            tile(1, "Not chosen", seconds, None),
            tile(
                2,
                "Asleep",
                tracks,
                Some(because!("It has no tracks").into()),
            ),
        ],
        chosen: Some(0),
        editing: true,
        reporter: none.clone(),
    };
    let switch = |id, position, sign, key| {
        let data = SwitchData {
            part: Part::Field(id, Spot::Whole),
            name: format!("Switch {id}").into(),
            position,
            asleep: None,
            key,
            sign,
            lit: false,
        };
        Switch::new(data, &none)
    };
    let key = || Some("A".into());
    let switches = [
        switch(10, Position::On, Some(Sign::Bar), key()),
        switch(11, Position::Off, Some(Sign::Pin), key()),
        switch(12, Position::Off, None, None),
    ];
    let switches = line()
        .gap(px(14.))
        .children(switches)
        .child(Chip::new("I", ink));
    let data = FieldData {
        trouble: Trouble::None,
        ..field(1, "Buttons", FieldShape::Under)
    };
    let choice = Card::default()
        .child(keys)
        .child(FieldRow::new(data, tiles, &none));
    sheet(cx)
        .child(clocks)
        .child(choice)
        .child(switches)
        .into_any_element()
}

pub fn players(_: &mut Window, cx: &mut App) -> AnyElement {
    use kit::row::Chosen;
    let none = Reporter::none();
    let row = |id, art: Art, hue, name: &'static str| RowData::new(id, art, hue, name);
    let told = |sign, at: &'static str, tone| Fact::Told(sign, at.into(), tone);
    let gone = |id, name| RowData {
        gone: true,
        fact: Fact::Text("Closed".into(), Tone::Warn),
        ..row(id, Art::Music, Hue::Sage, name)
    };
    let playing = |id, name| RowData {
        live: true,
        says: "Playing".into(),
        lamp: Some(("Playing".into(), Tone::Ok)),
        marks: vec![(Sign::Bar, "In the bar".into(), Tone::Plain)],
        fact: told(Sign::Playing, "1:35", Tone::Busy),
        work: Some(Work::Done(0.36)),
        ..row(id, Art::Music, Hue::Sage, name)
    };
    let rows = [
        (playing(1, "Plays, and has the bar"), Chosen::Open),
        (playing(2, "The same, not chosen"), Chosen::No),
        (
            RowData {
                says: "Paused".into(),
                marks: vec![(Sign::Pin, "Kept in the bar".into(), Tone::Plain)],
                fact: told(Sign::Pause, "31:08", Tone::Plain),
                work: Some(Work::Stands(0.53)),
                ..row(3, Art::Podcast, Hue::Clay, "Paused, and kept there by hand")
            },
            Chosen::No,
        ),
        (
            RowData {
                says: "Not confirmed".into(),
                fact: told(Sign::Help, "1:35", Tone::Warn),
                work: Some(Work::Running),
                ..row(4, Art::Book, Hue::Lilac, "Nobody knows")
            },
            Chosen::No,
        ),
        (gone(5, "Closed"), Chosen::Open),
        (gone(6, "Closed, not chosen"), Chosen::No),
        (
            RowData {
                says: "At its end".into(),
                fact: told(Sign::Check, "0:02", Tone::Plain),
                work: Some(Work::Stands(1.)),
                ..row(7, Art::Film, Hue::Rose, "At its end")
            },
            Chosen::No,
        ),
    ];
    let rows = rows.map(|(data, chosen)| {
        let ground = palette(cx).chosen;
        let filled = chosen == Chosen::Open;
        let row = div().w_full().rounded(kit::tokens::radius::CORNER);
        let row = if filled { row.bg(ground) } else { row };
        row.child(Row::new(data, chosen, &none))
    });
    sheet(cx)
        .w(size::LIST_WIDTH)
        .gap(size::ROW_GAP)
        .children(rows)
        .into_any_element()
}
