use super::*;

#[gpui::test]
fn a_question_is_called_what_it_asks(cx: &mut TestAppContext) {
    let told = told(cx, |reporter, _| {
        let question = Question {
            picture: Vec::new(),
            text: "Drop it?".into(),
            fields: Vec::new(),
            cancel: None,
            act: None,
            lit: false,
            reporter: reporter.clone(),
        };
        vec![question.into_any_element()]
    });
    assert_eq!(told, ["AlertDialog label=Question: Drop it?"]);
    adorns::<Picture>(&Picture {
        pieces: Vec::new(),
        big: false,
    });
}
