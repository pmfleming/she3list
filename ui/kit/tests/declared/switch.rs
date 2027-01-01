use super::*;

pub fn switch(id: u32, position: Position) -> SwitchData {
    SwitchData {
        id,
        belongs: Belongs::Field,
        name: "Wi-Fi".into(),
        position,
        asleep: None,
        key: None,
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
    assert_eq!(said, Described::new(kind).reports(Reports::Press(part)));
    let of_the_panel = SwitchData {
        belongs: Belongs::Panel,
        ..switch(7, Position::On)
    };
    let said = Switch::describe(&of_the_panel);
    assert_eq!(said.reports, Reports::Press(Part::Command(7)));
}

#[gpui::test]
fn a_switch_is_told_with_its_name_and_position(cx: &mut TestAppContext) {
    let told = told(cx, |reporter, _| {
        let all = [
            Position::Off,
            Position::On,
            Position::Mixed,
            Position::Doubt,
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
            "Switch label=Wi-Fi description=On for some toggled=Mixed",
            "Switch label=Wi-Fi description=Not known, it may be on toggled=Mixed",
            "Switch label=Wi-Fi description=Not known toggled=Mixed",
        ]
    );
}

#[gpui::test]
fn a_switch_that_sleeps_is_told_with_its_reason(cx: &mut TestAppContext) {
    let told = told(cx, |reporter, _| {
        let asleep = SwitchData {
            asleep: Some(because!("No city found").into()),
            ..switch(1, Position::Off)
        };
        vec![Switch::new(asleep, reporter).into_any_element()]
    });
    let wanted = "Switch label=Wi-Fi description=No city found toggled=False";
    assert_eq!(told, [wanted]);
}
