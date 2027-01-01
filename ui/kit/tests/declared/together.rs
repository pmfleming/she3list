use super::*;
use crate::{address::address, choice::choice, field_row::field, seek::seek};
use crate::{
    slider::{pair, slider},
    stepper::stepper,
    tiles::tiles,
};

#[gpui::test]
fn one_of_several_is_told_the_same_way_however_it_is_drawn(cx: &mut TestAppContext) {
    let said = Choice::describe(&choice());
    assert_eq!(said, Reel::describe(&choice()));
    assert_eq!(said.states, [State::Editing]);
    let option = |id| said.at(Part::Field(7, Spot::Option(id)));
    assert_eq!(option(2).states, [State::Wanted]);
    assert_eq!(option(3).asleep, Some(because!("Nothing plays").into()));
    assert_eq!(Tiles::describe(&tiles(&Reporter::none())).parts.len(), 2);

    let told = told(cx, |reporter, _| {
        let reel = ChoiceData { id: 9, ..choice() };
        vec![
            Choice::new(choice(), reporter).into_any_element(),
            Reel::new(reel, 3, &ScrollHandle::new(), reporter).into_any_element(),
            tiles(reporter).into_any_element(),
        ]
    });
    let options = [
        "RadioGroup label=Mode",
        "  RadioButton label=Quiet toggled=True",
        "  RadioButton label=Loud description=Asked for, not saved toggled=False",
        "  RadioButton label=Off description=Nothing plays toggled=False",
    ];
    assert_eq!(told[..4], options);
    assert_eq!(told[4..8], options);
    let tiles = [
        "RadioGroup label=Buttons",
        "  RadioButton label=Tracks toggled=False",
        "  RadioButton label=Seconds toggled=True",
    ];
    assert_eq!(told[8..], tiles);
}

#[gpui::test]
fn a_value_on_a_line_is_told_in_words(cx: &mut TestAppContext) {
    let states = Slider::describe(&slider()).states;
    assert_eq!(states, [State::Editing, State::Mixed]);
    assert_eq!(Pair::describe(&pair()).states, [State::Editing]);
    let states = |mark| Seek::describe(&seek(mark)).states;
    assert_eq!(states(SeekMark::Here), []);
    assert_eq!(states(SeekMark::Aim(0.5)), [State::Editing]);
    assert_eq!(states(SeekMark::Asked(0.5)), [State::Busy]);
    let told = told(cx, |reporter, _| {
        vec![
            Slider::new(slider(), reporter).into_any_element(),
            Pair::new(pair(), reporter).into_any_element(),
            Seek::new(seek(SeekMark::Here), reporter).into_any_element(),
        ]
    });
    assert_eq!(
        told,
        [
            "Slider label=Loudness value= description=Several values",
            "Slider label=Charge value=20% to 80%",
            "Slider label=Place value=1:20",
        ]
    );
}

#[gpui::test]
fn a_number_and_an_address_name_their_parts(cx: &mut TestAppContext) {
    let said = Address::describe(&address());
    let states = |at| said.at(Part::Field(5, Spot::Part(at))).states;
    assert_eq!(states(2), [State::Editing]);
    assert_eq!(states(3), [State::Invalid]);
    let told = told(cx, |reporter, _| {
        vec![
            Stepper::new(stepper(), reporter).into_any_element(),
            Address::new(address(), reporter).into_any_element(),
        ]
    });
    assert_eq!(
        told,
        [
            "SpinButton label=Sleeps in value=15 min",
            "  Button label=Sleeps in: less",
            "  Button label=Sleeps in: more",
            "Group label=Its net value=192.0.2.700/24",
            "  SpinButton label=Its net: number 1 value=192",
            "  SpinButton label=Its net: number 2 value=0",
            "  SpinButton label=Its net: number 3 value=2",
            "  SpinButton label=Its net: number 4 value=700 description=Not valid",
            "  SpinButton label=Its net: length value=24",
        ]
    );
}

#[gpui::test]
fn what_stands_in_a_field_or_the_search_is_told_and_not_what_is_around_it(cx: &mut TestAppContext) {
    let said = FieldRow::describe(&field(Trouble::Failed, Marker::On));
    assert_eq!(said.states, [State::Marked, State::Failed]);
    assert_eq!(said.reports, Reports::Press(Part::Field(6, Spot::Whole)));
    let asleep = FieldData {
        asleep: Some(because!("Nobody is there").into()),
        ..field(Trouble::None, Marker::None)
    };
    let said = FieldRow::describe(&asleep).asleep;
    assert_eq!(said, Some(because!("Nobody is there").into()));
    let told = told(cx, |reporter, cx| {
        let search = cx.new(|cx| TextField::new(cx).label("Search"));
        let secret = cx.new(|cx| {
            let mut field = TextField::new(cx).label("Word").secret();
            field.set_text("abc", cx);
            field
        });
        let head = ListHead {
            search,
            searching: true,
            asleep: None,
            inside: vec![ButtonData::new(1, Sign::Near, "Look again")],
            switch: None,
            buttons: Vec::new(),
            busy: false,
            lit: false,
            reporter: reporter.clone(),
        };
        let said = ListHead::describe(&head);
        assert_eq!(said.at(Part::Search).states, [State::Editing]);
        let failed = field(Trouble::Failed, Marker::None);
        let only_words = FieldData {
            id: 7,
            words: Some("Moss".into()),
            ..field(Trouble::None, Marker::None)
        };
        vec![
            head.into_any_element(),
            FieldRow::new(failed, secret, reporter).into_any_element(),
            FieldRow::new(only_words, div().child("Moss"), reporter).into_any_element(),
        ]
    });
    assert_eq!(
        told,
        [
            "TextInput label=Search value=",
            "Button label=Look again",
            "PasswordInput label=Word value=•••",
            "Status label=Its name: Not saved",
            "Group label=Its name value=Moss",
        ]
    );
}

/// GPUI takes two things for one if their elements have one id, and panics over it in a test.
#[gpui::test]
fn two_of_every_control_stand_side_by_side(cx: &mut TestAppContext) {
    let told = told(cx, |reporter, cx| {
        let mut both = |first: Id| -> Vec<AnyElement> {
            let id = |at| first + at;
            let named = |name: &str| format!("{name} {first}").into();
            let text = cx.new(|cx| TextField::new(cx).label(format!("Text {first}")));
            let of = |at, name: &str, value: AnyElement| {
                let data = FieldData {
                    id: id(at),
                    name: named(name),
                    ..field(Trouble::Saving, Marker::None)
                };
                FieldRow::new(data, value, reporter).into_any_element()
            };
            let choice = |at, name: &str| ChoiceData {
                id: id(at),
                name: named(name),
                ..choice()
            };
            let slider = SliderData {
                id: id(1),
                name: named("Slider"),
                ..slider()
            };
            let pair = PairData {
                id: id(2),
                name: named("Pair"),
                ..pair()
            };
            let seek = SeekData {
                id: id(3),
                name: named("Seek"),
                ..seek(SeekMark::Here)
            };
            let stepper = StepperData {
                id: id(4),
                name: named("Stepper"),
                ..stepper()
            };
            let address = AddressData {
                id: id(5),
                name: named("Address"),
                ..address()
            };
            let tiles = Tiles {
                id: id(8),
                name: named("Tiles"),
                ..tiles(reporter)
            };
            let reel = Reel::new(choice(7, "Reel"), 3, &ScrollHandle::new(), reporter);
            vec![
                of(
                    1,
                    "Slider",
                    Slider::new(slider, reporter).into_any_element(),
                ),
                of(2, "Pair", Pair::new(pair, reporter).into_any_element()),
                of(3, "Seek", Seek::new(seek, reporter).into_any_element()),
                of(
                    4,
                    "Stepper",
                    Stepper::new(stepper, reporter).into_any_element(),
                ),
                of(
                    5,
                    "Address",
                    Address::new(address, reporter).into_any_element(),
                ),
                of(
                    6,
                    "Choice",
                    Choice::new(choice(6, "Choice"), reporter).into_any_element(),
                ),
                of(7, "Reel", reel.into_any_element()),
                of(8, "Tiles", tiles.into_any_element()),
                of(9, "Text", text.into_any_element()),
            ]
        };
        [both(10), both(30)].into_iter().flatten().collect()
    });
    let of = |first: &str| {
        let all = told.iter().filter(|it| it.contains(first));
        all.count()
    };
    // Nine controls, two steps, five numbers, and nine that are being saved.
    assert_eq!((of(" 10"), of(" 30")), (25, 25), "{told:#?}");
}

/// A press on any of them is a press on the field.
#[test]
fn what_is_in_a_field_that_does_not_apply_says_why() {
    let why = || Some(because!("Nobody is there").into());
    let tiles = tiles(&Reporter::none());
    let all = [
        Choice::describe(&ChoiceData {
            asleep: why(),
            ..choice()
        }),
        Tiles::describe(&Tiles {
            asleep: why(),
            ..tiles
        }),
        Slider::describe(&SliderData {
            asleep: why(),
            ..slider()
        }),
        Pair::describe(&PairData {
            asleep: why(),
            ..pair()
        }),
        Seek::describe(&SeekData {
            asleep: why(),
            ..seek(SeekMark::Here)
        }),
        Stepper::describe(&StepperData {
            asleep: why(),
            ..stepper()
        }),
        Address::describe(&AddressData {
            asleep: why(),
            ..address()
        }),
    ];
    for said in all {
        let parts = said.parts.iter().filter(|it| it.kind != Kind::Track);
        for it in [&said].into_iter().chain(parts) {
            assert_eq!(it.asleep, why(), "{it:?}");
        }
    }
}

/// So no panel has to add a state or a sentence to the kit for what only it knows.
#[test]
fn a_panel_says_in_its_own_words_how_a_thing_stands() {
    let data = |it: Described| it.says("Nothing comes through").says("").says("In use");
    let kind = Kind::Heading {
        name: "Moss".into(),
    };
    let said = data(Described::new(kind).is(State::Live, true));
    let own = State::Said("Nothing comes through".into());
    assert_eq!(said.states[1], own);
    assert_eq!(said.states.len(), 3, "empty words say nothing");
    let all = said.description().unwrap();
    assert_eq!(all, "In use · Nothing comes through");
}
