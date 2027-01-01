use super::*;

#[test]
fn the_head_of_a_page_is_its_name_and_its_state() {
    let head = PageHead {
        tile: Tile::Number("2".into()),
        name: "Example disk".into(),
        state: Some("Full".into()),
        lamp: Some(Tone::Warn),
        main: None,
        enter: false,
        seats: Vec::new(),
        brief: false,
        lit: false,
        reporter: Reporter::none(),
    };
    assert_eq!(words::<PageHead>(&head), "Example disk: Full");
    holds::<PageBody>(&PageBody::default());
}

#[gpui::test]
fn the_search_over_a_list_takes_the_keys(cx: &mut TestAppContext) {
    let head = ListHead {
        search: cx.new(TextField::new),
        editing: true,
        asleep: None,
        inside: Vec::new(),
        switch: None,
        buttons: Vec::new(),
        busy: false,
        lit: false,
        reporter: Reporter::none(),
    };
    let said = ListHead::describe(&head);
    assert_eq!(said.at(Part::Search).states, [State::Editing]);
}
