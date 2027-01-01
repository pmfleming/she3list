use super::*;

pub fn tabs(reporter: &Reporter) -> Tabs {
    let tab = |id, name: &'static str| TabData {
        id,
        sign: Sign::Tag,
        name: name.into(),
        key: None,
        tells: None,
        asleep: None,
    };
    let second = TabData {
        tells: Some(Tells::Unsaved),
        ..tab(2, "Settings")
    };
    let third = TabData {
        asleep: Some(because!("Pick one first").into()),
        tells: Some(Tells::Error),
        ..tab(3, "About")
    };
    Tabs::new(vec![tab(1, "Main"), second, third], Some(1), reporter)
}

#[gpui::test]
fn the_tabs_say_which_is_open_and_which_sleeps(cx: &mut TestAppContext) {
    let said = Tabs::describe(&tabs(&Reporter::none()));
    let second = said.at(Part::Tab(2));
    let kind = Kind::Tab {
        name: "Settings".into(),
        open: false,
        at: 2,
        of: 3,
    };
    assert_eq!(
        (&second.kind, &second.states[..]),
        (&kind, &[State::Unsaved][..])
    );
    assert_eq!(said.at(Part::Tab(3)).states, [State::Failed]);
    let told = told(cx, |reporter, _| vec![tabs(reporter).into_any_element()]);
    assert_eq!(
        told,
        [
            "TabList",
            "  Tab label=Main selected=true",
            "  Tab label=Settings description=Not saved selected=false",
            "  Tab label=About description=Failed · Pick one first selected=false",
        ]
    );
}
