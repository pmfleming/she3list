use super::*;

#[gpui::test]
fn a_message_says_whom_it_is_from_and_what(cx: &mut TestAppContext) {
    let told = told(cx, |reporter, _| {
        let toast = ToastData {
            id: 1,
            icon: Art::Disk.into(),
            hue: Hue::Sand,
            name: "Example disk".into(),
            age: "now".into(),
            text: "It is full".into(),
            tone: Tone::Warn,
            buttons: Vec::new(),
            share: None,
            marked: true,
        };
        assert_eq!(Toast::describe(&toast).states, [State::Marked]);
        vec![Toast::new(toast, reporter).into_any_element()]
    });
    assert_eq!(told, ["Alert label=Example disk: It is full"]);
}
