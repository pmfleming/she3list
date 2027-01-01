use super::*;

pub fn row(reporter: &Reporter) -> Row {
    let data = RowData {
        tick: Some(true),
        adds: Some(ButtonData::new(9, Sign::Plus, "Save Example disk")),
        work: Some(Work::Busy),
        away: true,
        note: "the old one".into(),
        buttons: vec![ButtonData::new(5, Sign::Play, "Play")],
        ..RowData::new(2, Art::Disk, Hue::Sand, "Example disk")
    };
    Row::new(data, Chosen::Open, reporter)
}

#[gpui::test]
fn a_row_names_what_can_be_pressed_on_it(cx: &mut TestAppContext) {
    let said = Row::describe(&row(&Reporter::none()).marked(true));
    assert_eq!(said.states, [State::Marked, State::Busy, State::Away]);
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
                away: true,
                ..plain(2, "Fern")
            },
            RowData {
                locked: Some(because!("You shut it out").into()),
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
            "ListItem label=Reed description=You shut it out selected=false",
            "ListItem label=Slate description=Gone selected=false",
        ]
    );
}

/// What stands at the right end is most of what a row is there for.
#[test]
fn a_row_tells_what_stands_at_its_right_end() {
    let told = |fact| {
        let data = RowData {
            fact,
            live: true,
            ..RowData::new(1, Art::Disk, Hue::Sand, "Moss")
        };
        let row = Row::new(data, Chosen::No, &Reporter::none());
        Row::describe(&row).description().unwrap().to_string()
    };
    assert_eq!(told(Fact::None), "In use");
    let text = Fact::Text("Nothing plugged in".into(), Tone::Plain);
    assert_eq!(told(text), "In use · Nothing plugged in");
    assert_eq!(told(Fact::Level(0.43, "43%".into())), "In use · 43%");
    let news = Fact::Count("2".into(), "2 new files".into());
    assert_eq!(told(news), "In use · 2 new files");
    let banned = Fact::Sign(Sign::Ban, "Shut out".into(), Tone::Error);
    assert_eq!(told(banned), "In use · Shut out");
    let there = There {
        air: Some((Art::SkyRainDay, "17°".into())),
        sky: "Rain".into(),
        ink: None,
        time: "03:20".into(),
        day: "+1".into(),
    };
    assert_eq!(told(Fact::There(there)), "In use · Rain, 17°, 03:20 +1");
    let muted = Fact::Told(Sign::Mute, "Muted".into(), Tone::Plain);
    assert_eq!(told(muted), "In use · Muted");
    let ends = |words: &'static str| {
        Fact::Ends(Ends {
            words: words.into(),
            value: "64%".into(),
            key: "L".into(),
            ..Ends::default()
        })
    };
    assert_eq!(told(ends("3 h left")), "In use · 3 h left, 64%");
    assert_eq!(told(ends("")), "In use · 64%");
    assert_eq!(told(Fact::Ends(Ends::default())), "In use");
}

/// Also its picture, its light, its ring and the signs on it, each once.
#[test]
fn a_row_tells_what_its_signs_say() {
    let data = RowData {
        says: "Paused".into(),
        lamp: Some(("Paused".into(), Tone::Warn)),
        ring: Some(("Not saved".into(), Tone::Busy)),
        marks: vec![
            (Sign::Pin, "Kept in the bar".into(), Tone::Plain),
            (Sign::Call, "In a call".into(), Tone::Warn),
        ],
        fact: Fact::Told(Sign::Pause, "1:35".into(), Tone::Plain),
        ..RowData::new(1, Art::Disk, Hue::Sand, "Moss")
    };
    let said = Row::describe(&Row::new(data, Chosen::No, &Reporter::none()));
    assert_eq!(
        said.description().unwrap(),
        "Paused · Not saved · Kept in the bar · In a call · 1:35"
    );
}

#[test]
#[should_panic(expected = "a sign on a row does not say what it is")]
fn a_sign_on_a_row_without_words_is_found() {
    let data = RowData {
        marks: vec![(Sign::Pin, "".into(), Tone::Plain)],
        ..RowData::new(1, Art::Disk, Hue::Sand, "Moss")
    };
    Row::describe(&Row::new(data, Chosen::No, &Reporter::none()));
}
