use super::*;

fn column(stands: [On; 2]) -> ColumnData {
    let seat = |name: &'static str, value: &'static str, stand| Seat {
        icon: Sign::Tag.into(),
        hue: Hue::Teal,
        live: false,
        name: name.into(),
        note: "".into(),
        sign: None,
        value: value.into(),
        tone: Tone::Plain,
        says: "".into(),
        stand,
    };
    ColumnData {
        id: 6,
        name: "Programs on Moss".into(),
        asleep: None,
        places: vec![
            Seat {
                says: "Stays there".into(),
                ..seat("Fern", "40%", stands[0])
            },
            Seat {
                live: true,
                note: "USB".into(),
                ..seat("Reed", "", stands[1])
            },
        ],
        before: "".into(),
        after: "2 more ↓".into(),
        says: "".into(),
    }
}

/// Each seat is told by itself, and the column says where the marker is, so that a marker
/// that goes along is heard to do so.
#[gpui::test]
fn a_column_tells_of_each_of_its_seats_and_where_the_marker_is(cx: &mut TestAppContext) {
    let said = Column::describe(&column([On::Plain, On::Aside]));
    assert_eq!(said.reports, Reports::Press(Part::Field(6, Spot::Whole)));
    let told = told(cx, |reporter, _| {
        let marked = ColumnData {
            says: "At Fern, 1 of 4".into(),
            ..column([On::Marked, On::Chosen])
        };
        let asleep = ColumnData {
            asleep: Some(because!("Only programs are sent").into()),
            places: Vec::new(),
            after: "".into(),
            ..column([On::Plain; 2])
        };
        let all = [column([On::Plain, On::Aside]), marked, asleep];
        let all = all.into_iter().zip(1..);
        let all = all.map(|(data, id)| Column::new(ColumnData { id, ..data }, 190., reporter));
        all.map(IntoElement::into_any_element).collect()
    });
    assert_eq!(
        told,
        [
            "ListBox label=Programs on Moss description=2 more ↓",
            "  ListBoxOption label=Fern description=40% · Stays there selected=false",
            "  ListBoxOption label=Reed, USB description=In use selected=false",
            "ListBox label=Programs on Moss description=At Fern, 1 of 4 · 2 more ↓",
            "  ListBoxOption label=Fern description=40% · Stays there selected=false",
            "  ListBoxOption label=Reed, USB description=In use selected=true",
            "ListBox label=Programs on Moss description=Only programs are sent",
        ]
    );
}
