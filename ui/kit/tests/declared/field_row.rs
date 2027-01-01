use super::*;

pub fn field(trouble: Trouble, marker: Marker) -> FieldData {
    FieldData {
        id: 6,
        sign: Sign::Tag,
        name: "Its name".into(),
        marker,
        trouble,
        asleep: None,
        shape: FieldShape::Box,
        words: None,
    }
}

/// What stands in the line is told by itself and knows nothing of it. Only words do not.
#[gpui::test]
fn what_is_wrong_with_a_field_is_told_once(cx: &mut TestAppContext) {
    let all = [
        (Trouble::Invalid, "Not valid", "Not valid"),
        (Trouble::Failed, "Not saved", "Failed"),
        (Trouble::Saving, "Being saved", "Being saved"),
        (Trouble::Waiting, "Waits to be saved", "Waits to be saved"),
    ];
    for (trouble, beside, itself) in all {
        let told = told(cx, move |reporter, _| {
            let control = field(trouble, Marker::None);
            let words = FieldData {
                id: 7,
                name: "Its net".into(),
                words: Some("Moss".into()),
                ..field(trouble, Marker::None)
            };
            let line = |data| FieldRow::new(data, div(), reporter).into_any_element();
            vec![line(control), line(words)]
        });
        let beside = format!("Status label=Its name: {beside}");
        let itself = format!("Group label=Its net value=Moss description={itself}");
        assert_eq!(told, [beside, itself]);
    }
}

/// A field that is a part of a larger picture lies over all of it, and so over the others.
#[gpui::test]
fn a_field_on_a_larger_picture_reports_nothing_itself(cx: &mut TestAppContext) {
    let free = || FieldData {
        shape: FieldShape::Free(20., 40.),
        ..field(Trouble::Failed, Marker::On)
    };
    let said = FieldRow::describe(&free());
    assert_eq!(said.reports, Reports::Nothing);
    assert_eq!(said.states, [State::Marked, State::Failed]);
    let only = FieldData {
        shape: FieldShape::Only,
        ..field(Trouble::None, Marker::None)
    };
    let said = FieldRow::describe(&only).reports;
    assert_eq!(said, Reports::Press(Part::Field(6, Spot::Whole)));
    let told = told(cx, move |reporter, _| {
        let row = FieldRow::new(free(), div(), reporter).into_any_element();
        vec![div().relative().size_full().child(row).into_any_element()]
    });
    assert_eq!(told, ["Status label=Its name: Not saved"]);
}

#[test]
fn a_card_says_nothing_itself() {
    holds::<Card>(&Card::default());
}
