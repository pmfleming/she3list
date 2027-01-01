use super::*;

fn fan() -> FanData {
    FanData {
        id: 5,
        name: "Level of Moss".into(),
        asleep: None,
        value: "60%".into(),
        hue: Hue::Teal,
        share: Some(0.6),
        waves: Waves::Plain,
        hold: Hold::Known,
        was: None,
        typed: None,
        sign: None,
        says: "".into(),
    }
}

/// What its colours and its signs mean is told in the words of its owner.
#[gpui::test]
fn a_level_as_waves_is_told_with_all_that_they_show(cx: &mut TestAppContext) {
    let said = Fan::describe(&fan());
    let whole = Reports::Press(Part::Field(5, Spot::Whole));
    let picture = Described::new(Kind::Track).reports(Reports::Picture(5));
    assert_eq!((said.reports, &said.parts[..]), (whole, &[picture][..]));
    let held = FanData {
        was: Some(0.8),
        ..fan()
    };
    assert_eq!(Fan::describe(&held).states, [State::Editing]);
    let told = told(cx, |reporter, _| {
        let all = [
            fan(),
            FanData {
                hold: Hold::Asked,
                ..fan()
            },
            FanData {
                waves: Waves::Quiet,
                sign: Some(Sign::Mute),
                says: "Muted".into(),
                ..fan()
            },
            FanData {
                value: "Not known".into(),
                share: None,
                asleep: Some(because!("No level known").into()),
                ..fan()
            },
        ];
        let all = all.into_iter().zip(1..);
        let all = all.map(|(data, id)| Fan::new(FanData { id, ..data }, 190., reporter));
        all.map(IntoElement::into_any_element).collect()
    });
    assert_eq!(
        told,
        [
            "Slider label=Level of Moss value=60%",
            "Slider label=Level of Moss value=60% description=Busy",
            "Slider label=Level of Moss value=60% description=Muted",
            "Slider label=Level of Moss value=Not known description=No level known",
        ]
    );
}
