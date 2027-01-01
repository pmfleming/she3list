use super::*;

#[gpui::test]
fn a_button_is_told_with_its_reason(cx: &mut TestAppContext) {
    let held = ButtonData {
        on: Some(true),
        busy: true,
        danger: true,
        ..ButtonData::new(3, Sign::Mic, "Listen")
    };
    let said = Button::describe(&held);
    assert_eq!(said.states, [State::Busy, State::Danger]);
    assert_eq!(said.reports, Reports::Press(Part::Command(3)));
    let told = told(cx, |reporter, _| {
        let asleep = ButtonData {
            asleep: Some(because!("Not now").into()),
            ..ButtonData::new(1, Sign::Play, "Play")
        };
        let held = ButtonData {
            on: Some(false),
            busy: true,
            danger: true,
            ..ButtonData::new(2, Sign::Mic, "Listen")
        };
        let all = [asleep, held].map(|it| Button::new(it, Place::Seat, reporter));
        all.map(IntoElement::into_any_element).into()
    });
    assert_eq!(
        told,
        [
            "Button label=Play description=Not now",
            "Button label=Listen description=Busy toggled=False"
        ]
    );
}
