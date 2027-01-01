use super::*;

#[test]
fn a_line_to_read_gives_its_words() {
    let read = ReadLine {
        sign: Sign::Bt,
        name: "Number".into(),
        value: "12".into(),
        name_width: px(100.),
        locked: Some(because!("The thing brings it").into()),
        end: None,
    };
    assert_eq!(words::<ReadLine>(&read), "Number: 12");
    let said = ReadLine::describe(&read);
    assert_eq!(said.description().unwrap(), "The thing brings it");
}

#[test]
fn a_line_of_the_log_says_when_and_whether_it_failed() {
    let log = LogLine {
        sign: Sign::Bt,
        tone: Tone::Error,
        time: "10:20".into(),
        text: "It stopped".into(),
    };
    assert_eq!(words::<LogLine>(&log), "10:20, It stopped");
    assert_eq!(LogLine::describe(&log).states, [State::Failed]);
}

#[test]
fn what_is_known_is_one_line() {
    let known = |text: &'static str| Known {
        sign: Sign::Bt,
        text: text.into(),
        keeps: false,
    };
    let known = KnownLine(vec![known("Radio"), known("Live")]);
    assert_eq!(words::<KnownLine>(&known), "Radio, Live");
}

#[test]
fn a_time_has_its_note() {
    let clock = |note: &'static str| ClockLine {
        time: "2:30".into(),
        figures: Figures::Aimed,
        note: note.into(),
        buttons: Vec::new(),
    };
    assert_eq!(words::<ClockLine>(&clock("")), "2:30");
    assert_eq!(words::<ClockLine>(&clock("of 4:00")), "2:30, of 4:00");
}

#[test]
fn what_a_key_cannot_do_says_why() {
    let key = |key: &'static str| KeyPart::Key(key.into());
    let why = Some(because!("Nothing plays").into());
    let keys = KeysLine {
        sign: Sign::Bt,
        name: "In the bar".into(),
        parts: vec![key("A"), KeyPart::Does(Sign::Play, why), key("B")],
    };
    assert_eq!(words::<KeysLine>(&keys), "In the bar: A, B");
    let parts = KeysLine::describe(&keys).parts;
    let asleep = parts.iter().filter_map(|it| it.asleep.as_ref());
    assert_eq!(asleep.count(), 1);
}

#[test]
fn a_note_only_says_that_it_is_written() {
    let note = Note {
        content: div().into_any_element(),
        editing: true,
    };
    assert_eq!(Note::describe(&note).states, [State::Editing]);
    holds::<Note>(&note);
}
