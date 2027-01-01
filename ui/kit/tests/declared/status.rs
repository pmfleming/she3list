use super::*;

/// Also if only a part of it is drawn.
#[gpui::test]
fn the_status_line_is_told_whole(cx: &mut TestAppContext) {
    let status = StatusData {
        text: "Saved".into(),
        whole: Some("Saved for all of them".into()),
        tone: Tone::Ok,
        ..StatusData::default()
    };
    let told = told(cx, move |_, _| {
        vec![Status::new(status.clone()).into_any_element()]
    });
    assert_eq!(told, ["Status label=Saved for all of them"]);
    let plain = Status::describe(&StatusData {
        text: "Saved".into(),
        ..StatusData::default()
    });
    assert_eq!(plain.kind.name().unwrap(), "Saved");
}
