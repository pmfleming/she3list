use super::*;

pub fn row(reporter: &Reporter) -> Row {
    let data = RowData {
        tick: Some(true),
        adds: Some(ButtonData::new(9, Sign::Plus, "Save Example disk")),
        work: Some(Work::Running),
        quiet: true,
        note: "the old one".into(),
        buttons: vec![ButtonData::new(5, Sign::Play, "Play")],
        ..RowData::new(2, Art::Disk, Hue::Sand, "Example disk")
    };
    Row::new(data, Chosen::Open, reporter)
}

#[gpui::test]
fn a_row_names_what_can_be_pressed_on_it(cx: &mut TestAppContext) {
    let said = Row::describe(&row(&Reporter::none()).marked(true));
    assert_eq!(said.states, [State::Marked, State::Busy, State::Quiet]);
    assert_eq!(said.reports, Reports::Press(Part::Row(2)));
    let ghost = Row::describe(&row(&Reporter::none()).ghost(true));
    let reports = [&ghost].into_iter().chain(&ghost.parts);
    let reports: Vec<_> = reports.map(|it| it.reports).collect();
    assert_eq!(reports, [Reports::Nothing; 3], "nothing answers on a shade");
    let told = told(cx, |reporter, _| {
        let heading = Heading {
            name: "Near by".into(),
            count: Some("2".into()),
            busy: true,
        };
        vec![heading.into_any_element(), row(reporter).into_any_element()]
    });
    assert_eq!(
        told,
        [
            "Heading label=Near by, 2 description=Busy",
            "ListItem label=Example disk, the old one description=Busy · Out of reach selected=true",
            "  Button label=Save Example disk",
            "    CheckBox label=Pick Example disk, the old one toggled=True",
            "  Button label=Play",
        ]
    );
}

#[gpui::test]
fn a_row_is_told_with_all_that_is_true_of_the_thing(cx: &mut TestAppContext) {
    let told = told(cx, |reporter, _| {
        let plain = |id, name: &'static str| RowData::new(id, Art::Disk, Hue::Sand, name);
        let rows = [
            RowData {
                live: true,
                ..plain(1, "Moss")
            },
            RowData {
                quiet: true,
                ..plain(2, "Fern")
            },
            RowData {
                blocked: true,
                ..plain(3, "Reed")
            },
            RowData {
                gone: true,
                ..plain(4, "Slate")
            },
        ];
        let rows = rows.map(|data| Row::new(data, Chosen::No, reporter));
        rows.map(IntoElement::into_any_element).into()
    });
    assert_eq!(
        told,
        [
            "ListItem label=Moss description=In use selected=false",
            "ListItem label=Fern description=Out of reach selected=false",
            "ListItem label=Reed description=Not allowed selected=false",
            "ListItem label=Slate description=Gone selected=false",
        ]
    );
}
