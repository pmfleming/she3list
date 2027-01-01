use super::*;
use crate::tabs::tabs;

/// Nothing behind a question can be pressed, so it is not offered either.
#[gpui::test]
fn what_lies_behind_a_question_is_not_told(cx: &mut TestAppContext) {
    let frame = |asks| {
        move |reporter: &Reporter, _: &mut App| {
            let button = |id, name: &str| {
                let data = ButtonData::new(id, Sign::Play, name.to_owned());
                Button::new(data, Place::Seat, reporter)
            };
            let status = StatusData {
                text: "Saved".into(),
                ..StatusData::default()
            };
            let frame = Frame::new(button(1, "Over the list"), button(2, "In it"), status);
            let frame = frame.page(button(3, "On the page"), Some(tabs(reporter)));
            let frame = match asks {
                true => frame.over(button(4, "Yes")),
                false => frame,
            };
            vec![div().h(px(300.)).child(frame).into_any_element()]
        }
    };
    let roles = |told: Vec<String>| {
        let roles = told.iter().map(|it| it.trim().split(' ').next().unwrap());
        roles.map(str::to_owned).collect::<Vec<_>>().join(" ")
    };
    let plain = roles(told(cx, frame(false)));
    assert_eq!(
        plain,
        "Group Button Button Status Button TabList Tab Tab Tab"
    );
    assert_eq!(roles(told(cx, frame(true))), "Group Status Button");
}
