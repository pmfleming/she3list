//! Scenes of the parts a page, a question and a toast are made of.

use gpui::{
    AnyElement, App, IntoElement as _, ParentElement as _, ScrollHandle, SharedString, Styled as _,
    Window, div, px,
};
use kit::address::{self, Address, AddressData};
use kit::because;
use kit::button::ButtonData;
use kit::choice::{Arrangement, Choice, ChoiceData, OptionData, REEL_LINE, Reel};
use kit::field_row::{Card, FieldData, FieldRow, FieldShape, Trouble};
use kit::frame::Frame;
use kit::head::PageBody;
use kit::lines::{LogLine, Note, ReadLine};
use kit::page::{Gauge, Gauges, Nothing, PageBones, Picked, Shelf, Stand, StandIn};
use kit::question::{Piece, Question};
use kit::seam::Reporter;
use kit::slider::{End, PAIR_BAND, Pair, PairData, Slider, SliderData};
use kit::status::{StatusData, Tone};
use kit::stepper::{Stepper, StepperData};
use kit::switch::{Position, Switch, SwitchData};
use kit::toast::{Toast, ToastData};
use kit::tokens::{Hue, size};
use kit::{Art, Sign};

use crate::scenes::{apart, field, sheet};

fn slider(id: u32, share: f32) -> SliderData {
    SliderData {
        id,
        name: SharedString::default(),
        asleep: None,
        share,
        shares: Vec::new(),
        value: format!("{}%", (share * 100.).round()).into(),
        editing: false,
    }
}

pub fn numbers(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let line = |data: FieldData, value: AnyElement| FieldRow::new(data, value, &none);
    let bare = |id, name| field(id, name, FieldShape::Bare);
    let end = |id, name| field(id, name, FieldShape::End);
    let open = |data| FieldData {
        editing: true,
        ..data
    };
    let sliders = [
        (bare(1, "At rest"), slider(1, 0.55)),
        (
            open(bare(2, "Moved")),
            SliderData {
                editing: true,
                ..slider(2, 0.2)
            },
        ),
        (bare(3, "At its end"), slider(3, 1.)),
        (
            bare(4, "Several"),
            SliderData {
                shares: vec![0.35, 0.55],
                ..slider(4, 0.35)
            },
        ),
    ];
    let stepper = |id, value: &'static str| StepperData {
        id,
        name: SharedString::default(),
        asleep: None,
        value: value.into(),
        unit: " min".into(),
        invalid: false,
        editing: false,
        fresh: false,
    };
    let steppers = [
        (end(5, "A number"), stepper(5, "15")),
        (
            open(end(6, "Typed over")),
            StepperData {
                editing: true,
                fresh: true,
                ..stepper(6, "20")
            },
        ),
        (
            FieldData {
                trouble: Trouble::Invalid,
                ..end(7, "Too high")
            },
            StepperData {
                invalid: true,
                ..stepper(7, "900")
            },
        ),
    ];
    let pair = |id, name: &'static str, editing| PairData {
        id,
        name: name.into(),
        asleep: None,
        lower: 0.65,
        upper: 0.75,
        values: ["70%".into(), "80%".into()],
        least: 0.7,
        forbidden: 0.16,
        editing,
        ticks: vec![(0.16, "40".into()), (0.35, "50".into()), (1., "100".into())],
    };
    let address = |id, editing, invalid| AddressData {
        id,
        name: "Address".into(),
        asleep: None,
        parts: ["198", "51", "100", "7", "24"].map(Into::into),
        network: 24,
        editing,
        invalid,
    };
    let tall = |id, name| field(id, name, FieldShape::Tall(PAIR_BAND));
    let place = |id, name| field(id, name, FieldShape::Tall(address::BAND));
    sheet(cx)
        .child(
            Card::default()
                .children(sliders.map(|(data, value)| {
                    let name = data.name.clone();
                    let value = SliderData { name, ..value };
                    line(data, Slider::new(value, &none).into_any_element())
                }))
                .children(steppers.map(|(data, value)| {
                    let name = data.name.clone();
                    let value = StepperData { name, ..value };
                    line(data, Stepper::new(value, &none).into_any_element())
                })),
        )
        .child(
            Card::default()
                .child(line(
                    tall(8, "A pair"),
                    Pair::new(pair(8, "A pair", None), &none).into_any_element(),
                ))
                .child(line(
                    open(tall(9, "Held")),
                    Pair::new(pair(9, "Held", Some(End::Upper)), &none).into_any_element(),
                ))
                .child(line(
                    open(place(10, "Address")),
                    Address::new(address(10, Some(2), None), &none).into_any_element(),
                )),
        )
        .into_any_element()
}

fn options(names: &[&'static str], icons: &[Sign]) -> Vec<OptionData> {
    let entry = |(at, name): (usize, &&'static str)| OptionData {
        id: at as u32,
        icon: icons.get(at).map(|sign| (*sign).into()),
        name: (*name).into(),
        asleep: None,
    };
    names.iter().enumerate().map(entry).collect()
}

fn choice(id: u32, options: Vec<OptionData>, arrangement: Arrangement) -> ChoiceData {
    ChoiceData {
        id,
        name: SharedString::default(),
        asleep: None,
        options,
        chosen: Some(1),
        wanted: None,
        editing: false,
        arrangement,
    }
}

pub fn choices(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let line = |data: FieldData, value: ChoiceData| {
        let name = data.name.clone();
        let value = Choice::new(ChoiceData { name, ..value }, &none);
        FieldRow::new(data, value, &none)
    };
    let words = || {
        options(
            &["Calm", "Even", "Loud"],
            &[Sign::Leaf, Sign::Wave, Sign::Vol],
        )
    };
    let mut asleep = options(&["Calm", "Even", "Loud"], &[]);
    asleep[2].asleep = Some(because!("It is too late for that").into());
    let art = [
        Art::Buds,
        Art::Headphones,
        Art::Speaker,
        Art::Phone,
        Art::Keyboard,
        Art::Mouse,
        Art::Laptop,
        Art::Unknown,
    ];
    let mut pictures = options(
        &[
            "Earbuds", "Headset", "Speaker", "Phone", "Keys", "Mouse", "Computer", "Unknown",
        ],
        &[],
    );
    for (option, art) in pictures.iter_mut().zip(art) {
        option.icon = Some(art.into());
    }
    let many = ["One", "Two", "Three", "Four", "Five", "Six", "Seven"];
    let bare = |id, name| field(id, name, FieldShape::Bare);
    let tall = |id, name| field(id, name, FieldShape::Tall(px(36.)));
    let reel = ScrollHandle::new();
    reel.set_offset(gpui::point(px(0.), -REEL_LINE));
    let editing = ChoiceData {
        editing: true,
        ..choice(2, words(), Arrangement::Line)
    };
    let failed = ChoiceData {
        wanted: Some(2),
        ..choice(3, words(), Arrangement::Line)
    };
    let first = Card::default()
        .child(line(
            bare(1, "With signs"),
            choice(1, words(), Arrangement::Line),
        ))
        .child(line(
            FieldData {
                editing: true,
                ..bare(2, "Edited")
            },
            editing,
        ))
        .child(line(
            FieldData {
                trouble: Trouble::Failed,
                ..bare(3, "Not saved")
            },
            failed,
        ))
        .child(line(
            bare(4, "One asleep"),
            choice(4, asleep, Arrangement::Line),
        ))
        .child(line(
            FieldData {
                trouble: Trouble::Saving,
                ..bare(5, "Pictures")
            },
            choice(5, pictures, Arrangement::Pictures),
        ));
    let long = ChoiceData {
        name: "A long list".into(),
        ..choice(7, options(&many, &[]), Arrangement::Line)
    };
    let reel = Reel::new(long, 3, &reel, &none);
    let second = Card::default()
        .child(line(
            tall(6, "In lines"),
            choice(6, options(&many, &[]), Arrangement::Lines(4)),
        ))
        .child(FieldRow::new(tall(7, "A long list"), reel, &none))
        .child(line(
            bare(8, "Only signs"),
            choice(8, words(), Arrangement::Signs(44)),
        ));
    sheet(cx).child(first).child(second).into_any_element()
}

pub fn lines(_: &mut Window, cx: &mut App) -> AnyElement {
    let read = |sign, name: &'static str, value: &'static str| ReadLine {
        sign,
        name: name.into(),
        value: value.into(),
        name_width: size::FIELD_NAME,
        locked: Some(because!("It comes with the thing").into()),
        end: None,
    };
    let log = |sign, tone, time: &'static str, text: &'static str| LogLine {
        sign,
        tone,
        time: time.into(),
        text: text.into(),
    };
    let none = Reporter::none();
    let copy = ButtonData::new(1, Sign::Copy, "Copy").key("Y");
    let written = "The first line.\nAnd a second one.";
    let note = FieldRow::new(
        FieldData {
            words: Some(written.into()),
            ..field(3, "Note", FieldShape::Tall(px(42.)))
        },
        Note {
            content: written.into_any_element(),
            editing: false,
        },
        &none,
    );
    let gauge = |share, art, value: &'static str| Gauge {
        share,
        art,
        value: value.into(),
        name: None,
        hue: Hue::Sage,
    };
    sheet(cx)
        .child(Gauges(vec![
            gauge(Some(0.46), Art::Bud, "46%"),
            gauge(None, Art::Case, "–"),
            gauge(Some(1.), Art::Battery, "100%"),
        ]))
        .child(
            Card::default()
                .child(ReadLine {
                    end: Some(
                        kit::button::Button::new(copy, kit::button::Place::Flat, &none)
                            .into_any_element(),
                    ),
                    ..read(Sign::Bt, "Address", "00:00:5E:00:53:01")
                })
                .child(note),
        )
        .child(
            Card::default()
                .child(log(Sign::Check, Tone::Ok, "06:30", "It runs again"))
                .child(log(Sign::Failed, Tone::Error, "09:12", "It stopped"))
                .child(log(Sign::Leaf, Tone::Plain, "08:00", "Nothing special")),
        )
        .into_any_element()
}

pub fn questions(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let cancel = |name| ButtonData::new(1, Sign::Cross, name).key("Esc");
    let switch = SwitchData {
        part: kit::seam::Part::Field(1, kit::seam::Spot::Whole),
        name: "Trusted".into(),
        position: Position::On,
        asleep: None,
        key: None,
        sign: None,
        lit: false,
    };
    let tile = Piece::Tile(Art::Speaker.into(), Hue::Steel);
    let ask = |picture, text: &'static str, fields, no, act| Question {
        picture,
        text: text.into(),
        fields,
        cancel: Some(cancel(no)),
        act: Some(act),
        lit: false,
        reporter: none.clone(),
    };
    let forget = ButtonData {
        danger: true,
        ..ButtonData::new(2, Sign::Trash, "Forget").key("↵")
    };
    let pair = ButtonData {
        asleep: Some(because!("Type the code first").into()),
        ..ButtonData::new(3, Sign::Plus, "Pair").key("↵")
    };
    let first = ask(
        vec![Piece::Plain(Art::Laptop.into()), Piece::Cut, tile.clone()],
        "Forget the speaker?",
        vec![],
        "Keep it",
        forget,
    );
    let trusted = FieldRow::new(
        field(1, "Trusted", FieldShape::End),
        Switch::new(switch, &none),
        &none,
    );
    let second = ask(
        vec![tile, Piece::Left(8, 0.6), Piece::More("+2".into())],
        "A question of more than one line is set in smaller letters, in the same place",
        vec![trusted.into_any_element()],
        "Cancel",
        pair,
    );
    sheet(cx)
        .flex_row()
        .items_start()
        .child(apart(0).child(first))
        .child(apart(1).child(second))
        .into_any_element()
}

pub fn toasts(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let away = |id| ButtonData::new(id, Sign::Cross, format!("Dismiss message {id}"));
    let toast = |id, name: &'static str, text: &'static str| ToastData {
        id,
        icon: Art::Phone.into(),
        hue: Hue::Teal,
        name: name.into(),
        age: "now".into(),
        text: text.into(),
        tone: Tone::Plain,
        buttons: vec![away(id)],
        share: None,
        marked: false,
    };
    let toasts = [
        ToastData {
            share: Some(0.7),
            ..toast(1, "Example phone", "Two pictures were received")
        },
        ToastData {
            marked: true,
            buttons: vec![ButtonData::new(9, Sign::Open, "Open"), away(2)],
            ..toast(2, "Example phone", "The keyboard is on this one")
        },
        ToastData {
            tone: Tone::Warn,
            icon: Art::Battery.into(),
            hue: Hue::Sand,
            ..toast(
                3,
                "A sender with a long name",
                "This one is urgent, and what it says goes on over two lines before it is cut off at the end",
            )
        },
        ToastData {
            tone: Tone::Error,
            ..toast(4, "Example disk", "It could not be saved")
        },
    ];
    sheet(cx)
        .children(toasts.map(|data| Toast::new(data, &none)))
        .into_any_element()
}

pub fn stand_ins(_: &mut Window, _: &mut App) -> AnyElement {
    let none = Reporter::none();
    let status = StatusData {
        text: "Looking for things".into(),
        tone: Tone::Busy,
        ..Default::default()
    };
    let picked = Picked {
        things: vec![
            Piece::Tile(Art::Buds.into(), Hue::Steel),
            Piece::Tile(Art::Phone.into(), Hue::Teal),
            Piece::More("+4".into()),
        ],
        buttons: vec![
            ButtonData::new(1, Sign::All, "Pick all").key("Ctrl A"),
            ButtonData::new(2, Sign::Cross, "Pick none").key("K"),
        ],
        lit: false,
        reporter: none.clone(),
    };
    let shelf = Shelf {
        buttons: vec![
            ButtonData::new(3, Sign::Again, "Again").key("G"),
            ButtonData::new(4, Sign::Undo, "Back").key("T"),
        ],
        lit: false,
        reporter: none,
    };
    let head = div()
        .flex()
        .flex_col()
        .h(px(250.))
        .pt(px(14.))
        .child(StandIn(Stand::Holes(3)));
    let page = div()
        .flex()
        .flex_col()
        .size_full()
        .child(PageBones)
        .child(PageBody::default().child(picked).child(shelf))
        .child(Nothing {
            pieces: vec![
                Piece::Plain(Art::Laptop.into()),
                Piece::Link(Hue::Sage),
                Piece::Outline(Sign::Plus),
            ],
            text: Some("Nothing yet".into()),
        });
    Frame::new(head, StandIn(Stand::Bones(6)), status)
        .page(page, None)
        .into_any_element()
}
