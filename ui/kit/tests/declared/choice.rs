use super::*;

pub fn choice() -> ChoiceData {
    let option = |id, name: &'static str, asleep| OptionData {
        id,
        icon: None,
        name: name.into(),
        asleep,
    };
    ChoiceData {
        id: 7,
        name: "Mode".into(),
        asleep: None,
        options: vec![
            option(1, "Quiet", None),
            option(2, "Loud", None),
            option(3, "Off", Some(because!("Nothing plays").into())),
        ],
        chosen: Some(1),
        wanted: Some(2),
        editing: true,
        arrangement: Arrangement::Line,
    }
}
