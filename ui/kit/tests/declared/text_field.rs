use super::*;

/// Not in the description, not when that is printed, and not in what is told.
#[gpui::test]
fn nobody_learns_a_secret_from_what_is_told(cx: &mut TestAppContext) {
    let field = cx.new(|cx| TextField::new(cx).label("Word").secret());
    field.update(cx, |field, cx| field.set_text("Moss7", cx));
    for shown in [false, true] {
        field.update(cx, |field, cx| {
            field.reveal(shown, cx);
            let said = TextField::describe(field);
            let Kind::Text { value, .. } = &said.kind else {
                panic!("a field for text is {:?}", said.kind);
            };
            assert_eq!(*value, Typed::Secret(5));
            assert!(!format!("{said:?}").contains("Moss"), "{said:?}");
        });
        let field = field.clone();
        let told = told(cx, move |_, _| vec![field.clone().into_any_element()]);
        assert_eq!(told, ["PasswordInput label=Word value=•••••"]);
    }
}
