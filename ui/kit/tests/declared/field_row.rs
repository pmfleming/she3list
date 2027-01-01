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

#[test]
fn a_card_says_nothing_itself() {
    holds::<Card>(&Card::default());
}
